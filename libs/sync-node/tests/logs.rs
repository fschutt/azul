//! The append logs: the numbers and the places that the server gives, the account's cap, bounded reads, the
//! author's right and signature, the same message sent twice, the rows of a log and the determinism of the state.
//! The bytes of a record are in `record.rs`, the packs in `packs.rs`, what a device notices in `reading.rs`.
//!
//! Implements planning/architecture.md section 5.13 (`log_append`, `log_get`: server-sequenced small
//! sealed records, compacted by clients into packs; every record carries its author and a
//! signature; uncompacted bytes are capped per account), section 2.5 (limits) and section 2.16
//! (`logs`).

mod common;

use azlin_regbase::{RecordNumber, RecordPlace};
use azlin_seams::sim::Rng;
use azlin_seams::{ByteCount, FakeScheme, Hash48, VerifyError};
use azlin_sync_node::{
    record_size, running, AccountLogQuota, AppendLog, AppendRefusal, Appended, Behind,
    CompactNotice, Freed, LogResumeRefusal, LoggedRecord, OldPack, ReadPage, RecordRefused,
    SignedRecord, TidyUp, WhichLog, LOG_CAP, READ_PAGE_BYTES, READ_PAGE_MAX, RECORD_OVERHEAD,
};
use common::*;

fn new_log() -> AppendLog {
    AppendLog::new(log_id(1, 1), account(1))
}

fn quota() -> AccountLogQuota {
    AccountLogQuota::new(account(1))
}

/// Devices 1 and 2 may append to space 1.
fn access() -> FakeAccess {
    FakeAccess::open(1, &[1, 2])
}

fn add(
    log: &mut AppendLog,
    q: &mut AccountLogQuota,
    who: &FakeAccess,
    device_n: u8,
    sealed: &[u8],
    at_secs: u64,
) -> Result<Appended, AppendRefusal> {
    let record = says(log, device_n, sealed);
    log.append(record, at(at_secs), q, who)
}

/// A log with these messages, one after the other at the seconds 1, 2, ..., and its quota.
fn filled(messages: &[Vec<u8>]) -> (AppendLog, AccountLogQuota) {
    let (mut log, mut q, who) = (new_log(), quota(), access());
    for (n, sealed) in (1u64..).zip(messages) {
        add(&mut log, &mut q, &who, 1, sealed, n).expect("there is room");
    }
    (log, q)
}

fn sizes(log: &AppendLog) -> Vec<u64> {
    log.records()
        .map(|row| record_size(&row.record).get())
        .collect()
}

#[test]
fn append_assigns_consecutive_seq_from_1() {
    let (mut log, mut q, who) = (new_log(), quota(), access());
    assert_eq!((log.last_seq(), log.end()), (None, None));
    let mut hash = Hash48::ZERO;
    for n in 1..=5u64 {
        let record = says(&log, 1, format!("m{n}").as_bytes());
        hash = running(&hash, record.text_bytes());
        let place = RecordPlace {
            number: seq(n),
            running: hash,
        };
        let appended = log.append(record, at(100 + n), &mut q, &who);
        assert_eq!(appended, Ok(Appended::Now(place)));
        assert_eq!(log.end(), Some(place));
    }
    assert_eq!(log.last_seq(), Some(seq(5)));
    assert_eq!(log.len(), 5);
    // The record the log keeps has the number and the leader's stamp, and the author.
    let rows: Vec<&LoggedRecord> = log.records().collect();
    assert_eq!((rows[0].seq, rows[0].at), (seq(1), at(101)));
    assert_eq!(rows[0].record.text().author, author(1));
    assert_eq!(rows[4].seq, seq(5));
    // Two devices share the one sequence.
    let appended = add(&mut log, &mut q, &who, 2, b"from two", 200).expect("append");
    assert_eq!(appended.place().number, seq(6));
}

/// A record costs its text, its signature, and 64 bytes for its row.
#[test]
fn the_account_pays_for_the_text_and_the_signature() {
    let (log, q) = filled(&[vec![1; 100], vec![2; 3_000]]);
    let texts: usize = log.records().map(|row| row.record.text_bytes().len()).sum();
    let expected = texts + 2 * (64 + FakeScheme::SIG_LEN);
    assert_eq!(RECORD_OVERHEAD.get(), 64);
    assert!(texts > 3_100, "the text has the message in it");
    assert_eq!(q.used(), ByteCount::of_len(expected));
    assert_eq!(log.uncompacted_bytes(), ByteCount::of_len(expected));
}

#[test]
fn append_at_the_account_cap_is_quota_exceeded_with_a_compact_notice() {
    let who = access();
    // The cap is exactly what these four messages cost.
    let messages = vec![vec![3u8; 100]; 4];
    let cap = filled(&messages).1.used();
    let mut log = new_log();
    let mut q = AccountLogQuota::with_cap(account(1), cap);
    for (n, sealed) in (1u64..).zip(&messages) {
        add(&mut log, &mut q, &who, 1, sealed, n).expect("the fourth fits exactly");
    }
    let before = (log.state_hash(), q.state_hash());
    let notice = CompactNotice {
        account: account(1),
        used: cap,
        cap,
    };
    assert_eq!(
        add(&mut log, &mut q, &who, 1, &[3; 100], 5),
        Err(AppendRefusal::QuotaExceeded { notice })
    );
    assert_eq!(q.notice(), notice);
    // The shortest message does not fit either.
    assert_eq!(
        add(&mut log, &mut q, &who, 2, b"s", 6),
        Err(AppendRefusal::QuotaExceeded { notice })
    );
    assert_eq!(
        (log.state_hash(), q.state_hash()),
        before,
        "a refused append changes nothing"
    );
    assert_eq!(log.last_seq(), Some(seq(4)), "it took no number");
    // The default cap is 1 GiB.
    assert_eq!(LOG_CAP.get(), 1 << 30);
    assert_eq!(quota().cap(), LOG_CAP);
}

#[test]
fn cap_is_per_account_across_logs_not_per_log() {
    // §5.13 "a bot appending all day": ONE quota for the account, whatever logs it spreads over.
    let who = access();
    let cap = filled(&vec![vec![1u8; 100]; 3]).1.used();
    let mut q = AccountLogQuota::with_cap(account(1), cap);
    let mut first = AppendLog::new(log_id(1, 1), account(1));
    let mut second = AppendLog::new(log_id(1, 2), account(1));
    add(&mut first, &mut q, &who, 1, &[1; 100], 1).expect("first log");
    add(&mut first, &mut q, &who, 1, &[2; 100], 2).expect("first log");
    add(&mut second, &mut q, &who, 1, &[3; 100], 3).expect("the third record of the account");
    // The fourth record of the account is refused in EITHER log, although each log alone is below
    // the cap.
    assert!(second.uncompacted_bytes() < cap && first.uncompacted_bytes() < cap);
    for log in [&mut second, &mut first] {
        let refused = add(log, &mut q, &who, 1, &[4; 100], 4);
        assert!(
            matches!(refused, Err(AppendRefusal::QuotaExceeded { .. })),
            "{refused:?}"
        );
    }
    // Another account has a quota of its own.
    let mut other_q = AccountLogQuota::with_cap(account(2), cap);
    let mut other_log = AppendLog::new(log_id(2, 1), account(2));
    let other_access = FakeAccess::open(2, &[1]);
    let other = add(&mut other_log, &mut other_q, &other_access, 1, &[6; 100], 6);
    assert!(other.is_ok(), "{other:?}");
    // A log wired to another account's quota is refused, not counted.
    let before = (first.state_hash(), q.state_hash(), other_q.state_hash());
    let refused = add(&mut first, &mut other_q, &who, 1, b"x", 7);
    assert_eq!(refused, Err(AppendRefusal::WrongQuota));
    assert_eq!(
        (first.state_hash(), q.state_hash(), other_q.state_hash()),
        before
    );
}

#[test]
fn read_is_bounded_by_count_and_bytes_and_resumable() {
    let (log, _) = filled(
        &(1..=600u64)
            .map(|n| vec![(n % 200) as u8; 10])
            .collect::<Vec<_>>(),
    );
    // The count: 256 whatever is asked for.
    match log.read(seq(1), 1000, ByteCount::mib(10)) {
        ReadPage::Records { records, next } => {
            assert_eq!(records.len(), usize::from(READ_PAGE_MAX));
            assert_eq!(records[0].seq, seq(1));
            assert_eq!(records[255].seq, seq(256));
            assert_eq!(next, Some(seq(257)));
        }
        other => panic!("{other:?}"),
    }
    // Following `next` reads everything once, in order, in pages of the limit asked for.
    let mut got = Vec::new();
    let mut from = Some(seq(1));
    let mut pages = 0;
    while let Some(start) = from {
        match log.read(start, 100, ByteCount::mib(1)) {
            ReadPage::Records { records, next } => {
                assert!(records.len() <= 100 && !records.is_empty());
                got.extend(records.iter().map(|r| r.seq.get()));
                from = next;
                pages += 1;
            }
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(pages, 6);
    assert_eq!(got, (1..=600u64).collect::<Vec<_>>());
    // Reading past the end: nothing, and nothing to continue from.
    assert_eq!(
        log.read(seq(601), 10, ByteCount::mib(1)),
        ReadPage::Records {
            records: Vec::new(),
            next: None
        }
    );
    // A limit of 0 counts as 1.
    match log.read(seq(10), 0, ByteCount::mib(1)) {
        ReadPage::Records { records, next } => {
            assert_eq!(records.len(), 1);
            assert_eq!(next, Some(seq(11)));
        }
        other => panic!("{other:?}"),
    }

    // The bytes: as many records as fit the budget, and one in any case, so that the reader advances.
    let (big, _) = filled(&(1..=10u8).map(|n| vec![n; 400]).collect::<Vec<_>>());
    let of = sizes(&big);
    let (one, two, three) = (of[0], of[0] + of[1], of[0] + of[1] + of[2]);
    for (budget, expect) in [
        (10, 1),
        (one, 1),
        (two - 1, 1),
        (two, 2),
        (three - 1, 2),
        (three, 3),
    ] {
        match big.read(seq(1), 100, ByteCount::new(budget)) {
            ReadPage::Records { records, next } => {
                assert_eq!(records.len(), expect, "budget {budget}");
                assert_eq!(next, Some(seq(expect as u64 + 1)));
            }
            other => panic!("{other:?}"),
        }
    }
    // Whatever budget is asked for, a page never passes READ_PAGE_BYTES (1 MiB): 64 KiB messages, 20 of
    // them, and 15 fit.
    let (huge, _) = filled(&(1..=20u8).map(|n| vec![n; 65_536]).collect::<Vec<_>>());
    match huge.read(seq(1), 256, ByteCount::gib(1)) {
        ReadPage::Records { records, next } => {
            let bytes: u64 = records.iter().map(|r| record_size(&r.record).get()).sum();
            assert!(
                bytes <= READ_PAGE_BYTES.get(),
                "{} records, {bytes} bytes",
                records.len()
            );
            assert_eq!(records.len(), 15);
            assert_eq!(next, Some(seq(16)));
        }
        other => panic!("{other:?}"),
    }
}

// ---------------------------------------------------------------------------------------------
// Who wrote it, where, and after what
// ---------------------------------------------------------------------------------------------

/// The refusal of this record by a log that has one message, after a look that nothing changed.
fn refused(log: &AppendLog, q: &AccountLogQuota, record: SignedRecord) -> AppendRefusal {
    let (mut again, mut of_it) = (log.clone(), q.clone());
    let refusal = again
        .append(record, at(9), &mut of_it, &access())
        .expect_err("this record is not allowed");
    assert_eq!(again.state_hash(), log.state_hash());
    assert_eq!(of_it.state_hash(), q.state_hash());
    refusal
}

fn with_signature(record: &SignedRecord, signature: Vec<u8>) -> SignedRecord {
    SignedRecord::read(record.text_bytes(), signature, Vec::new()).expect("only the signature")
}

#[test]
fn author_signature_is_verified() {
    let (log, q) = filled(&[b"fine".to_vec()]);
    let good = says(&log, 1, b"original");
    let of = |why| AppendRefusal::Author(RecordRefused::BadSignature(why));
    // Another message with the signature of this one.
    let other = says(&log, 1, b"changed!");
    let tampered = with_signature(&other, good.signatures().to_vec());
    assert_eq!(refused(&log, &q, tampered), of(VerifyError::BadSignature));
    // Device 2 writes in the name of device 1.
    let by_two = says(&log, 2, b"original");
    let forged = with_signature(&good, by_two.signatures().to_vec());
    assert_eq!(refused(&log, &q, forged), of(VerifyError::BadSignature));
    // A signature of the wrong length, and none.
    let short = with_signature(&good, good.signatures()[1..].to_vec());
    assert_eq!(refused(&log, &q, short), of(VerifyError::Malformed));
    let none = with_signature(&good, Vec::new());
    assert_eq!(refused(&log, &q, none), of(VerifyError::Malformed));
    // The same message with its own signature is taken.
    let (mut log, mut q) = (log, q);
    assert!(log.append(good, at(9), &mut q, &access()).is_ok());
}

/// Somebody records what Anna wrote to one conversation and sends it to another one of the same space, or to
/// another space. Her signature is right, and the record names where it belongs.
#[test]
fn a_record_that_was_signed_for_another_log_is_refused() {
    let (log, q) = filled(&[b"fine".to_vec()]);
    for other in [
        log_id(1, 2),
        log_id(2, 1),
        azlin_sync_node::LogId {
            space: space(1),
            log: WhichLog::Orders,
        },
    ] {
        let mut record = text(other, 1, before(&log), message(b"moved"));
        if other.log == WhichLog::Orders {
            record.what = azlin_sync_node::What::Order(azlin_sync_node::Order::Stop {
                order: log.end().expect("one record"),
            });
        }
        assert_eq!(
            refused(&log, &q, signed(record)),
            AppendRefusal::OtherLog,
            "{other:?}"
        );
    }
}

#[test]
fn author_without_write_access_refused() {
    let mut who = access(); // devices 1 and 2 may append
    who.keys.insert(device(3), device_key(3)); // device 3 has a key but no grant
    who.readers.insert((device(3), space(1))); // it may even read the space
    who.writers.insert((device(4), space(1))); // device 4 has a grant and no key
    let (mut log, mut q) = (new_log(), quota());
    let before = (log.state_hash(), q.state_hash());
    let not_allowed = Err(AppendRefusal::Author(RecordRefused::NotAllowed));
    for device_n in [3, 4, 9] {
        let refused = add(&mut log, &mut q, &who, device_n, b"hello", 1);
        assert_eq!(refused, not_allowed, "device {device_n}");
    }
    // The grant is asked before the signature: a badly signed record of somebody who may not write is refused
    // for its author (no word about keys to a stranger).
    let bad = with_signature(&says(&log, 3, b"hello"), vec![0; 32]);
    assert_eq!(log.append(bad, at(4), &mut q, &who), not_allowed);
    // A grant to another space is no grant to this one.
    let elsewhere = FakeAccess::open(2, &[1]);
    let refused = add(&mut log, &mut q, &elsewhere, 1, b"hello", 5);
    assert_eq!(refused, not_allowed);
    assert_eq!(
        (log.state_hash(), q.state_hash()),
        before,
        "nothing was written"
    );
    // The device that may append can.
    assert!(add(&mut log, &mut q, &who, 1, b"hello", 6).is_ok());
}

/// The answer of the server got lost on the way, and the phone sends its message again. In the meantime
/// somebody else has written too.
#[test]
fn the_same_message_sent_twice_stands_there_once() {
    let who = access();
    let (mut log, mut q) = filled(&[b"hello".to_vec()]);
    let sent = says(&log, 1, b"are you there?");
    let first = log.append(sent.clone(), at(5), &mut q, &who).expect("new");
    assert!(matches!(first, Appended::Now(_)));
    add(&mut log, &mut q, &who, 2, b"yes", 6).expect("Carl writes");
    let before = (log.state_hash(), q.state_hash());
    assert_eq!(
        log.append(sent.clone(), at(7), &mut q, &who),
        Ok(Appended::Already(first.place()))
    );
    // Signed again it is still the same message.
    let mut stranger = access();
    stranger.keys.insert(device(1), device_key(7));
    let again = with_signature(
        &sent,
        FakeScheme::sign(&device_key(7), &sent.signed_bytes()),
    );
    assert_eq!(
        log.append(again, at(8), &mut q, &stranger),
        Ok(Appended::Already(first.place()))
    );
    assert_eq!((log.state_hash(), q.state_hash()), before);
    // The same words after he has read more are a new message.
    let later = add(&mut log, &mut q, &who, 1, b"are you there?", 9).expect("new");
    assert!(matches!(later, Appended::Now(_)));
    assert_eq!(later.place().number, seq(4));
}

/// The author was shown another log than the one that stands here, or he invents a place.
#[test]
fn a_place_that_is_not_in_the_log_is_refused() {
    let (log, q) = filled(&[b"one".to_vec(), b"two".to_vec()]);
    let end = log.end().expect("two records");
    for place in [
        // The right number with another hash.
        RecordPlace {
            running: hash_of_fill(0xEE),
            ..end
        },
        // The right hash at another number.
        RecordPlace {
            number: seq(1),
            ..end
        },
        // A record that does not exist yet.
        RecordPlace {
            number: seq(3),
            ..end
        },
    ] {
        let record = signed(text(log.id(), 1, after(Some(place)), message(b"three")));
        assert_eq!(
            refused(&log, &q, record),
            AppendRefusal::NoSuchPlace {
                named: place.number
            }
        );
    }
    // Somebody who has not read the last message yet can write, and so can somebody who saw an empty log.
    let first = log.records().next().map(LoggedRecord::place);
    let (mut log, mut q) = (log, q);
    for place in [first, None] {
        let record = signed(text(log.id(), 1, after(place), message(b"late")));
        assert!(log.append(record, at(9), &mut q, &access()).is_ok());
    }
}

// ---------------------------------------------------------------------------------------------
// The state, and the rows
// ---------------------------------------------------------------------------------------------

/// Puts the first records that are here into a pack, up to the number `through`.
fn compact(
    log: &mut AppendLog,
    q: &mut AccountLogQuota,
    pack: u8,
    through: u64,
) -> (TidyUp, Vec<LoggedRecord>) {
    let rows: Vec<LoggedRecord> = log
        .records()
        .filter(|row| row.seq.get() <= through)
        .cloned()
        .collect();
    let tidy = TidyUp {
        pack: azlin_content::PackId::from_bytes([pack; 16]),
        from: after(log.compacted_through()),
        through: rows.last().expect("a record to pack").place(),
        count: rows.len() as u64,
        instead_of: None,
    };
    log.compact(&tidy, &rows, None, q)
        .expect("these are its rows");
    (tidy, rows)
}

#[test]
fn append_is_deterministic_across_two_replicas_state_hash() {
    // Two replicas apply the same entries in the same order and agree on the state at every step,
    // refusals included.
    let who = access();
    let cap = filled(&vec![vec![1u8; 60]; 8]).1.used();
    let mut a = (new_log(), AccountLogQuota::with_cap(account(1), cap));
    let mut b = (new_log(), AccountLogQuota::with_cap(account(1), cap));
    let mut rng = Rng::new(7);
    let mut applied = 0;
    for step in 0..40u64 {
        let device_n = if rng.chance(1, 2) { 1 } else { 2 };
        let sealed = rng.bytes(60);
        let ra = add(&mut a.0, &mut a.1, &who, device_n, &sealed, 100 + step);
        let rb = add(&mut b.0, &mut b.1, &who, device_n, &sealed, 100 + step);
        assert_eq!(ra, rb, "step {step}");
        applied += u32::from(ra.is_ok());
        if step == 20 {
            compact(&mut a.0, &mut a.1, 1, 2);
            compact(&mut b.0, &mut b.1, 1, 2);
        }
        assert_eq!(a.0.state_hash(), b.0.state_hash(), "step {step}");
        assert_eq!(a.1.state_hash(), b.1.state_hash(), "step {step}");
    }
    assert!((8..40).contains(&applied), "refusals too: {applied}");

    // A replica that differs in anything has another state.
    let base = |build: &dyn Fn(&mut AppendLog, &mut AccountLogQuota)| {
        let (mut log, mut q) = (new_log(), quota());
        build(&mut log, &mut q);
        log.state_hash()
    };
    let one = |device_n: u8, sealed: &'static [u8], secs: u64| {
        let who = &who;
        move |log: &mut AppendLog, q: &mut AccountLogQuota| {
            add(log, q, who, device_n, sealed, secs).expect("append");
        }
    };
    let mut states = vec![
        base(&one(1, b"one", 10)),
        base(&one(1, b"one", 11)),
        base(&one(1, b"two", 10)),
        base(&one(2, b"one", 10)),
        base(&|log, q| {
            one(1, b"one", 10)(log, q);
            one(1, b"one", 10)(log, q);
        }),
        base(&|log, q| {
            one(1, b"one", 10)(log, q);
            compact(log, q, 1, 1);
        }),
        base(&|_, _| {}),
        // Only the signature differs, and the running hash does not have it.
        base(&|log, q| {
            let mut who = access();
            who.keys.insert(device(1), device_key(7));
            let sent = says(log, 1, b"one");
            let signature = FakeScheme::sign(&device_key(7), &sent.signed_bytes());
            log.append(with_signature(&sent, signature), at(10), q, &who)
                .expect("append");
        }),
    ];
    let mut other_name = AppendLog::new(log_id(1, 2), account(1));
    add(&mut other_name, &mut quota(), &who, 1, b"one", 10).expect("append");
    states.push(other_name.state_hash());
    let count = states.len();
    states.sort();
    states.dedup();
    assert_eq!(states.len(), count);

    // The quota's state hash sees the figures.
    let mut used = quota();
    add(&mut new_log(), &mut used, &who, 1, b"one", 10).expect("append");
    for other in [
        AccountLogQuota::with_cap(account(1), ByteCount::new(1)),
        AccountLogQuota::with_cap(account(2), LOG_CAP),
        used,
    ] {
        assert_ne!(other.state_hash(), quota().state_hash());
    }
}

#[test]
fn a_log_resumes_from_its_rows_and_refuses_rows_that_do_not_hold_together() {
    let (mut log, mut q) = filled(&(1..=5u8).map(|n| vec![n; 30]).collect::<Vec<_>>());
    let resume = |behind, rows: &[LoggedRecord]| {
        AppendLog::resume(log_id(1, 1), account(1), behind, rows.to_vec())
    };
    let rows: Vec<LoggedRecord> = log.records().cloned().collect();
    assert_eq!(resume(Behind::Nothing, &rows), Ok(log.clone()));

    // After a compaction the rows go on from the hash at the end of the pack.
    compact(&mut log, &mut q, 1, 2);
    let through = log.compacted_through().expect("a pack");
    let packed = Behind::Packs { through };
    let rows: Vec<LoggedRecord> = log.records().cloned().collect();
    assert_eq!(resume(packed, &rows), Ok(log.clone()));
    // A log whose last record lies in a pack too keeps its end.
    let whole = Behind::Packs {
        through: log.end().expect("five records"),
    };
    let empty = resume(whole, &[]).expect("no row");
    assert_eq!((empty.end(), empty.len()), (log.end(), 0));

    // The pack is forgotten: the first row does not begin at zeros.
    let other_running = |n| Err(LogResumeRefusal::OtherRunning { seq: seq(n) });
    assert_eq!(resume(Behind::Nothing, &rows), other_running(3));
    // A row is missing, and nobody would see it by the numbers alone: after a restore they can have a gap.
    assert_eq!(
        resume(packed, &[rows[0].clone(), rows[2].clone()]),
        other_running(5)
    );
    // A message was changed on the disk.
    let mut changed = rows.clone();
    changed[1].record = signed(text(
        log.id(),
        1,
        rows[1].record.text().before,
        message(&[9; 30]),
    ));
    assert_eq!(resume(packed, &changed), other_running(4));
    // One row stands there twice.
    let in_order = |n| Err(LogResumeRefusal::NotInOrder { seq: seq(n) });
    let twice = [rows[0].clone(), rows[0].clone()];
    assert_eq!(resume(packed, &twice), in_order(3));
    // A row of another log.
    let mut foreign = rows.clone();
    foreign[0].record = signed(text(
        log_id(1, 2),
        1,
        rows[0].record.text().before,
        message(&[3; 30]),
    ));
    assert_eq!(
        resume(packed, &foreign),
        Err(LogResumeRefusal::OtherLog { seq: seq(3) })
    );

    // The quota resumes from its figures; a `used` above a lowered cap is allowed and refuses appends.
    let mut low = AccountLogQuota::resume(account(1), ByteCount::new(10), ByteCount::new(500));
    assert_eq!(low.used(), ByteCount::new(500));
    let refused = add(&mut new_log(), &mut low, &access(), 1, b"x", 1);
    assert!(matches!(refused, Err(AppendRefusal::QuotaExceeded { .. })));
}

/// After a restore the numbers go on above the highest one that was ever given. The gap is no fault, and the
/// running hash goes on from the last record that is there.
#[test]
fn a_gap_in_the_numbers_after_a_restore_is_no_fault() {
    let (log, _) = filled(&[vec![1; 10], vec![2; 10], vec![3; 10]]);
    let mut rows: Vec<LoggedRecord> = log.records().cloned().collect();
    rows[2].seq = seq(2_000);
    let again = AppendLog::resume(log_id(1, 1), account(1), Behind::Nothing, rows);
    let mut again = again.expect("the hashes hold together");
    assert_eq!(again.last_seq(), Some(seq(2_000)));
    let next = add(&mut again, &mut quota(), &access(), 1, b"next", 9).expect("append");
    assert_eq!(next.place().number, seq(2_001));
}

// ---------------------------------------------------------------------------------------------
// The property: a log against a model, over seeded schedules
// ---------------------------------------------------------------------------------------------

/// The model of one log: the test's own, written independently of the crate.
#[derive(Default)]
struct Model {
    /// (number, size, stamp, sealed bytes) of the uncompacted records.
    records: Vec<(u64, u64, u64, Vec<u8>)>,
    last: u64,
    compacted: u64,
    /// The last pack.
    pack: Option<(TidyUp, Vec<LoggedRecord>)>,
}

impl Model {
    fn bytes(&self) -> u64 {
        self.records.iter().map(|(_, size, _, _)| size).sum()
    }
}

/// What a read must answer, from the model.
fn model_read(
    model: &Model,
    from: u64,
    limit: u16,
    max_bytes: u64,
) -> Option<(Vec<u64>, Option<u64>)> {
    if model.compacted > 0 && from <= model.compacted {
        return None;
    }
    let count = usize::from(limit.clamp(1, 256));
    let budget = max_bytes.min(1 << 20);
    let mut taken = Vec::new();
    let mut spent = 0u64;
    let mut next = None;
    for (number, size, _, _) in model.records.iter().filter(|(n, ..)| *n >= from) {
        if taken.len() >= count || (!taken.is_empty() && spent + size > budget) {
            next = Some(*number);
            break;
        }
        spent += size;
        taken.push(*number);
    }
    Some((taken, next))
}

fn schedule(seed: u64) {
    let mut rng = Rng::new(seed);
    let cap = 1_000 + rng.below(5_000).expect("range");
    let mut q = AccountLogQuota::with_cap(account(1), ByteCount::new(cap));
    let mut logs = [
        AppendLog::new(log_id(1, 1), account(1)),
        AppendLog::new(log_id(1, 2), account(1)),
    ];
    let mut models = [Model::default(), Model::default()];
    let who = access();
    let mut now = 100u64;
    for step in 0..40u32 {
        let here = format!("seed {seed} step {step}");
        now += 1 + rng.below(5).expect("range");
        let l = usize::try_from(rng.below(2).expect("range")).expect("small");
        match rng.below(10).expect("range") {
            // An append: a valid one, one by a device with no grant, or one with a damaged signature.
            0..=5 => {
                let len = usize::try_from(1 + rng.below(300).expect("range")).expect("small");
                let sealed = rng.bytes(len);
                let used: u64 = models.iter().map(Model::bytes).sum();
                let kind = rng.below(10).expect("range");
                let device_n = match kind {
                    0 => 3,
                    _ => 1 + u8::from(rng.chance(1, 2)),
                };
                let mut record = says(&logs[l], device_n, &sealed);
                if kind == 1 {
                    record = with_signature(&record, vec![0; 32]);
                }
                let size = record_size(&record).get();
                let got = logs[l].append(record, at(now), &mut q, &who);
                match (kind, got) {
                    (0, Err(AppendRefusal::Author(RecordRefused::NotAllowed))) => {}
                    (1, Err(AppendRefusal::Author(RecordRefused::BadSignature(_)))) => {}
                    (2.., Err(AppendRefusal::QuotaExceeded { notice })) if used + size > cap => {
                        assert_eq!(notice.used.get(), used, "{here}");
                        assert_eq!(notice.cap.get(), cap, "{here}");
                    }
                    (2.., Ok(Appended::Now(place))) if used + size <= cap => {
                        let model = &mut models[l];
                        model.last += 1;
                        assert_eq!(place.number.get(), model.last, "{here}");
                        model.records.push((model.last, size, now, sealed));
                    }
                    (kind, got) => panic!("{here}: kind {kind}, {used} of {cap}, {got:?}"),
                }
            }
            // A read.
            6 | 7 => {
                let model = &models[l];
                let from = 1 + rng.below(model.last + 2).expect("range");
                let limit = u16::try_from(rng.below(300).expect("range")).expect("small");
                let max_bytes = rng.below(3_000).expect("range");
                let got = logs[l].read(seq(from), limit, ByteCount::new(max_bytes));
                match (model_read(model, from, limit, max_bytes), got) {
                    (None, ReadPage::Compacted { through }) => {
                        assert_eq!(through.get(), model.compacted, "{here}");
                    }
                    (Some((numbers, next)), ReadPage::Records { records, next: got }) => {
                        assert_eq!(got.map(RecordNumber::get), next, "{here}");
                        assert_eq!(records.len(), numbers.len(), "{here}: read from {from}");
                        for (row, number) in records.iter().zip(numbers) {
                            let (_, _, stamp, sealed) = model
                                .records
                                .iter()
                                .find(|(n, ..)| *n == number)
                                .expect("a record the model has");
                            assert_eq!(row.seq.get(), number, "{here}");
                            assert_eq!(row.at.as_secs(), *stamp);
                            assert_eq!(row.record.text().what, message(sealed));
                        }
                    }
                    (expect, got) => panic!("{here}: from {from}: {expect:?} against {got:?}"),
                }
            }
            // A pack after the last one, or one that takes the place of the last one.
            _ => {
                let model = &mut models[l];
                let Some(at_most) = model.records.len().checked_sub(1) else {
                    continue;
                };
                let taken = 1 + rng.below(at_most as u64 + 1).expect("range");
                let taken = usize::try_from(taken).expect("small");
                let new: Vec<LoggedRecord> = logs[l].records().take(taken).cloned().collect();
                let old = model.pack.take().filter(|_| rng.chance(1, 2));
                let (from, rows, instead_of) = match &old {
                    Some((tidy, rows)) => {
                        (tidy.from, [rows.clone(), new].concat(), Some(tidy.pack))
                    }
                    None => (after(logs[l].compacted_through()), new, None),
                };
                let tidy = TidyUp {
                    pack: azlin_content::PackId::from_bytes([u8::try_from(step).expect("40"); 16]),
                    from,
                    through: rows.last().expect("one record").place(),
                    count: rows.len() as u64,
                    instead_of,
                };
                let old = old
                    .as_ref()
                    .map(|(tidy, records)| OldPack { tidy, records });
                let freed: u64 = model.records.drain(..taken).map(|(_, size, ..)| size).sum();
                let before_used = q.used().get();
                assert_eq!(
                    logs[l].compact(&tidy, &rows, old, &mut q),
                    Ok(Freed {
                        records: taken as u64,
                        bytes: ByteCount::new(freed)
                    }),
                    "{here}"
                );
                assert_eq!(q.used().get(), before_used - freed, "{here}");
                model.compacted = tidy.through.number.get();
                model.pack = Some((tidy, rows));
            }
        }
        // After every step: the quota is exactly the bytes the two logs hold, and each log holds
        // exactly what its model holds.
        let used: u64 = models.iter().map(Model::bytes).sum();
        assert_eq!(q.used().get(), used, "{here}: the quota");
        assert!(used <= cap, "{here}: the cap holds");
        for (log, model) in logs.iter().zip(&models) {
            assert_eq!(log.uncompacted_bytes().get(), model.bytes(), "{here}");
            assert_eq!(log.len(), model.records.len(), "{here}");
        }
    }
    // The rows round-trip: a log rebuilt from them is the same state.
    for (log, model) in logs.iter().zip(&models) {
        let rows: Vec<LoggedRecord> = log.records().cloned().collect();
        let behind = match log.compacted_through() {
            None => Behind::Nothing,
            Some(through) => Behind::Packs { through },
        };
        let again = AppendLog::resume(log.id(), account(1), behind, rows).expect("its own rows");
        assert_eq!(again.state_hash(), log.state_hash(), "seed {seed}");
        assert_eq!(again.last_seq().map_or(0, RecordNumber::get), model.last);
    }
}

#[test]
fn logs_match_a_model_over_seeded_schedules() {
    for seed in 0..1_000u64 {
        schedule(seed);
    }
}
