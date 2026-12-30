//! The entries of the signed logs in the store: an entry is written with its rows or not at all, it is never replaced, a log is read page by
//! page, and two servers that hold different entries have different digests.

use azlin_keys::{ChainSeq, UnixTime};
use azlin_regbase::{AccountId, DeviceId, SpaceId};
use azlin_seams::{hash48, Hash48};

use crate::canon::{from_slice, to_vec};
use crate::digest::registry_digest;
use crate::entries::{
    each_entry, entries_digest, EntriesLimit, EntryKey, EntryRow, LogMark, LogOf,
    ENTRIES_PAGE_MOST, ENTRY_LENGTH_MOST,
};
use crate::rows::DeviceState;
use crate::store::{Overlay, RegistryStore};
use crate::testkit::{FaultyRead, Fixture};
use crate::{Change, MemRegistry, PageLimit, RegistryRead, StoreError};

const FOLDER: SpaceId = SpaceId::from_bytes([5; 16]);

fn account(n: u8) -> AccountId {
    AccountId::from_bytes([n; 16])
}

fn entry(account: AccountId, log: LogOf, seq: u64) -> EntryRow {
    let number = u8::try_from(seq % 251).unwrap();
    EntryRow {
        account,
        key: EntryKey {
            log,
            seq: ChainSeq::new(seq),
        },
        time: UnixTime::from_secs(1_800_000_000 + seq),
        hash: Hash48::from_bytes([number; 48]),
        entry: vec![number; 20],
    }
}

/// A log of `count` entries from the first one on.
fn log(account: AccountId, log: LogOf, count: u64) -> Vec<Change> {
    (0..count)
        .map(|seq| Change::AddEntry(entry(account, log, seq)))
        .collect()
}

fn numbers(r: &impl RegistryRead, account: AccountId, log: LogOf) -> Vec<u64> {
    let mut seen = Vec::new();
    each_entry(r, &account, EntryKey::first_of(log), |row| {
        seen.push(row.key.seq.get());
        Ok::<(), StoreError>(())
    })
    .unwrap();
    seen
}

/// Anna's phone is taken out: the entry and the row of the phone. When the entry cannot be written, the row is not written either.
#[test]
fn an_entry_and_its_rows_are_committed_together_or_not_at_all() {
    let mut fixture = Fixture::new();
    let (account, owner) = (fixture.account, fixture.owner);
    fixture.reg.commit(&log(account, LogOf::Team, 3)).unwrap();
    let before = registry_digest(&fixture.reg).unwrap();
    let phone = DeviceId::from_bytes([0x77; 16]);
    let row = fixture.device_row(account, owner, phone, DeviceState::Active);

    let refused = fixture.reg.commit(&[
        Change::PutDevice(row.clone()),
        Change::AddEntry(entry(account, LogOf::Team, 4)),
    ]);
    assert_eq!(refused, Err(StoreError::NotNext));
    assert_eq!(fixture.reg.device(&phone).unwrap(), None);
    assert_eq!(registry_digest(&fixture.reg).unwrap(), before);

    fixture
        .reg
        .commit(&[
            Change::PutDevice(row.clone()),
            Change::AddEntry(entry(account, LogOf::Team, 3)),
        ])
        .unwrap();
    assert_eq!(fixture.reg.device(&phone).unwrap(), Some(row));
    assert_eq!(numbers(&fixture.reg, account, LogOf::Team), [0, 1, 2, 3]);
}

#[test]
fn an_entry_that_stands_is_never_replaced_and_no_log_gets_a_gap() {
    let a = account(1);
    let mut reg = MemRegistry::new();
    // a log begins with number 0
    let second = entry(a, LogOf::Team, 1);
    assert_eq!(
        reg.commit(&[Change::AddEntry(second)]),
        Err(StoreError::NotNext)
    );
    reg.commit(&log(a, LogOf::Team, 3)).unwrap();

    // another entry at a place that is taken, the same entry once more, a gap, and two in the wrong order
    let mut other = entry(a, LogOf::Team, 1);
    other.entry = vec![9; 20];
    let refused = [
        vec![other],
        vec![entry(a, LogOf::Team, 2)],
        vec![entry(a, LogOf::Team, 4)],
        vec![entry(a, LogOf::Team, 4), entry(a, LogOf::Team, 3)],
        vec![entry(a, LogOf::Team, 3), entry(a, LogOf::Team, 3)],
    ];
    for rows in refused {
        let changes: Vec<Change> = rows.into_iter().map(Change::AddEntry).collect();
        assert_eq!(reg.commit(&changes), Err(StoreError::NotNext));
    }
    assert_eq!(numbers(&reg, a, LogOf::Team), [0, 1, 2]);
    assert_eq!(
        reg.log_entry(&a, &entry(a, LogOf::Team, 1).key).unwrap(),
        Some(entry(a, LogOf::Team, 1))
    );

    // each log counts for itself: the list of a folder begins at 0, and so does the team log of another account
    reg.commit(&log(a, LogOf::Space(FOLDER), 2)).unwrap();
    reg.commit(&log(account(2), LogOf::Team, 1)).unwrap();
    assert_eq!(numbers(&reg, a, LogOf::Team), [0, 1, 2]);
}

#[test]
fn an_entry_that_is_too_long_is_refused() {
    let a = account(1);
    let mut reg = MemRegistry::new();
    let mut row = entry(a, LogOf::Team, 0);
    row.entry = vec![0; ENTRY_LENGTH_MOST + 1];
    assert_eq!(
        reg.commit(&[Change::AddEntry(row.clone())]),
        Err(StoreError::TooLarge("a log entry"))
    );
    row.entry = vec![0; ENTRY_LENGTH_MOST];
    reg.commit(&[Change::AddEntry(row)]).unwrap();
}

#[test]
fn a_log_is_read_to_its_end_page_by_page() {
    let a = account(1);
    let page = ENTRIES_PAGE_MOST as u64;
    // a log that ends inside of a page, one that ends with a page, and one behind which another log stands
    for count in [0, 1, page - 1, page, page + 1, 2 * page, 2 * page + 7] {
        let mut reg = MemRegistry::new();
        reg.commit(&log(a, LogOf::Team, count)).unwrap();
        let expected: Vec<u64> = (0..count).collect();
        assert_eq!(numbers(&reg, a, LogOf::Team), expected);

        reg.commit(&log(a, LogOf::Space(FOLDER), 3)).unwrap();
        reg.commit(&log(account(2), LogOf::Team, 3)).unwrap();
        assert_eq!(numbers(&reg, a, LogOf::Team), expected);
        assert_eq!(numbers(&reg, a, LogOf::Space(FOLDER)), [0, 1, 2]);
        let end = reg.log_end(&a, &LogOf::Team).unwrap();
        assert_eq!(end.map(|row| row.key.seq.get()), count.checked_sub(1));
        let newest = reg.log_end(&a, &LogOf::Space(FOLDER)).unwrap();
        assert_eq!(newest.map(|row| row.key.seq.get()), Some(2));
    }
    // a page never has more entries than it may, whatever is asked for
    assert_eq!(EntriesLimit::new(5_000), Ok(EntriesLimit::MAX));
    assert_eq!(EntriesLimit::new(0), Err(StoreError::BadPage));
}

#[test]
fn a_failed_read_ends_the_reading_of_a_log_with_an_error() {
    let a = account(1);
    let mut reg = MemRegistry::new();
    reg.commit(&log(a, LogOf::Team, 2 * ENTRIES_PAGE_MOST as u64 + 1))
        .unwrap();
    for nth in 1..=3 {
        let faulty = FaultyRead::new(&reg, nth);
        let mut seen = 0;
        let result = each_entry(&faulty, &a, EntryKey::first_of(LogOf::Team), |_| {
            seen += 1;
            Ok::<(), StoreError>(())
        });
        assert_eq!(result, Err(StoreError::Unavailable));
        assert_eq!(seen, (nth - 1) * ENTRIES_PAGE_MOST);
        assert_eq!(
            entries_digest(&FaultyRead::new(&reg, nth), &a),
            Err(StoreError::Unavailable)
        );
    }
    // whoever reads the entries can end it too
    let result = each_entry(&reg, &a, EntryKey::first_of(LogOf::Team), |row| {
        if row.key.seq.get() == 5 {
            Err(StoreError::Corrupt("the sixth entry"))
        } else {
            Ok(())
        }
    });
    assert_eq!(result, Err(StoreError::Corrupt("the sixth entry")));
}

/// What the digest of the entries hashes, put together here once more: 1 and an entry for each of them, and behind the last entry of a log 2
/// and the mark of that log. This log has no mark yet.
#[test]
fn an_entry_and_a_mark_cannot_be_taken_for_each_other() {
    let a = account(1);
    let mut reg = MemRegistry::new();
    reg.commit(&log(a, LogOf::Team, 2)).unwrap();
    let part = |first: u8, bytes: Vec<u8>| [vec![first], bytes].concat();
    let parts = [
        part(1, to_vec(&entry(a, LogOf::Team, 0))),
        part(1, to_vec(&entry(a, LogOf::Team, 1))),
        part(2, to_vec(&None::<LogMark>)),
    ];
    let parts: Vec<&[u8]> = parts.iter().map(Vec::as_slice).collect();
    let by_hand = hash48("azlin-account-entries-v1", &parts);
    assert_eq!(entries_digest(&reg, &a), Ok(Some(by_hand)));
}

/// The dry run of a batch sees the entries that stand before it in the batch, and leaves the store alone.
#[test]
fn an_overlay_reads_like_the_store_after_the_commit() {
    let a = account(1);
    let mut reg = MemRegistry::new();
    reg.commit(&log(a, LogOf::Team, 30)).unwrap();
    reg.commit(&log(a, LogOf::Space(FOLDER), 5)).unwrap();
    let new: Vec<Change> = (30..45)
        .map(|seq| Change::AddEntry(entry(a, LogOf::Team, seq)))
        .collect();
    let mut committed = reg.clone();
    committed.commit(&new).unwrap();

    let mut overlay = Overlay::new(&reg);
    overlay.push(&new);
    for log in [LogOf::Team, LogOf::Space(FOLDER)] {
        assert_eq!(numbers(&overlay, a, log), numbers(&committed, a, log));
        assert_eq!(overlay.log_end(&a, &log), committed.log_end(&a, &log));
        for from in [0, 1, 29, 30, 31, 44, 45] {
            let from = EntryKey {
                log,
                seq: ChainSeq::new(from),
            };
            assert_eq!(overlay.log_entry(&a, &from), committed.log_entry(&a, &from));
            for limit in [1, 3, 1_000] {
                let limit = EntriesLimit::new(limit).unwrap();
                assert_eq!(
                    overlay.entries_page(&a, &from, limit),
                    committed.entries_page(&a, &from, limit)
                );
            }
        }
    }
    assert_eq!(
        registry_digest(&overlay).unwrap(),
        registry_digest(&committed).unwrap()
    );
    assert_eq!(numbers(&reg, a, LogOf::Team).len(), 30);
}

/// Two servers have the same entry with another signature under it. Their digests differ, so the difference is found.
#[test]
fn every_byte_of_every_entry_is_part_of_the_digest() {
    let fixture = Fixture::new();
    let a = fixture.account;
    let mut reg = fixture.reg.clone();
    assert_eq!(entries_digest(&reg, &a), Ok(None));
    let without = registry_digest(&reg).unwrap();
    reg.commit(&log(a, LogOf::Team, 40)).unwrap();
    let with = registry_digest(&reg).unwrap();
    assert_ne!(without, with);

    let mut time = entry(a, LogOf::Team, 35);
    time.time = UnixTime::from_secs(7);
    let mut hash = entry(a, LogOf::Team, 35);
    hash.hash = Hash48::from_bytes([0xee; 48]);
    let mut signature = entry(a, LogOf::Team, 35);
    signature.entry[19] ^= 1;
    for changed in [time, hash, signature] {
        let mut other = fixture.reg.clone();
        let mut changes = log(a, LogOf::Team, 40);
        changes[35] = Change::AddEntry(changed);
        other.commit(&changes).unwrap();
        assert_ne!(registry_digest(&other).unwrap(), with);
    }
    // the same entries in the list of a folder are another state
    let mut folder = fixture.reg.clone();
    folder.commit(&log(a, LogOf::Space(FOLDER), 40)).unwrap();
    assert_ne!(registry_digest(&folder).unwrap(), with);
}

#[test]
fn a_row_reads_back_as_it_was_written() {
    for row in [
        entry(account(1), LogOf::Team, 0),
        entry(account(1), LogOf::Space(FOLDER), u64::MAX),
    ] {
        let bytes = to_vec(&row);
        assert_eq!(from_slice::<EntryRow>(&bytes).unwrap(), row);
        for length in 0..bytes.len() {
            assert!(from_slice::<EntryRow>(&bytes[..length]).is_err());
        }
        // the byte behind the account says which log it is, and there are two kinds
        let mut unknown = bytes.clone();
        unknown[16] = 2;
        assert!(from_slice::<EntryRow>(&unknown).is_err());
    }
}

/// Nobody comes behind the last number that there is.
#[test]
fn the_last_number_has_no_next_one() {
    assert_eq!(EntryKey::last_of(LogOf::Team).next(), None);
    assert_eq!(
        EntryKey::first_of(LogOf::Team).next(),
        Some(entry(account(1), LogOf::Team, 1).key)
    );
}

/// Each entry and its time go into the mark, and so does what stood before.
#[test]
fn the_mark_of_a_log_covers_all_entries_and_their_times() {
    let a = account(1);
    let run = |rows: &[EntryRow]| {
        rows.iter().fold(None, |before: Option<LogMark>, row| {
            Some(LogMark::after(before.as_ref(), row, None))
        })
    };
    let rows: Vec<EntryRow> = (0..3).map(|seq| entry(a, LogOf::Team, seq)).collect();
    let right = run(&rows).unwrap();
    assert_eq!(right.settled, rows[2].time);
    for changed in 0..3 {
        let mut time = rows.clone();
        time[changed].time = UnixTime::from_secs(7);
        assert_ne!(run(&time).unwrap().run, right.run);
        let mut hash = rows.clone();
        hash[changed].hash = Hash48::from_bytes([0xee; 48]);
        assert_ne!(run(&hash).unwrap().run, right.run);
    }
    assert_ne!(run(&rows[1..]).unwrap().run, right.run);
    assert_eq!(from_slice::<LogMark>(&to_vec(&right)).unwrap(), right);
}

/// The regular work gets the logs in which something begins to count, the oldest first, in the store and in a dry run over it.
#[test]
fn the_logs_that_are_due_come_oldest_first() {
    let mark = |account: AccountId, log: LogOf, due: Option<u64>| LogMark {
        due: due.map(UnixTime::from_secs),
        ..LogMark::after(None, &entry(account, log, 0), None)
    };
    let (a, b) = (account(1), account(2));
    let first = [
        mark(a, LogOf::Team, Some(300)),
        mark(a, LogOf::Space(FOLDER), Some(100)),
        mark(b, LogOf::Team, Some(200)),
        mark(b, LogOf::Space(FOLDER), None),
    ];
    let later = [
        // it waits no longer, and another one begins to wait
        mark(a, LogOf::Space(FOLDER), None),
        mark(b, LogOf::Space(FOLDER), Some(200)),
    ];
    let mut reg = MemRegistry::new();
    reg.commit(&first.map(Change::PutLogMark)).unwrap();
    let folder_a = (a, LogOf::Space(FOLDER));
    let folder_b = (b, LogOf::Space(FOLDER));
    assert!(due(&reg, 99, 10).is_empty());
    assert_eq!(
        due(&reg, 300, 10),
        [folder_a, (b, LogOf::Team), (a, LogOf::Team)]
    );
    assert_eq!(due(&reg, 300, 1), [folder_a]);

    let mut overlay = Overlay::new(&reg);
    overlay.push(&later.map(Change::PutLogMark));
    assert_eq!(due(&overlay, 299, 10), [(b, LogOf::Team), folder_b]);
    assert_eq!(due(&overlay, 299, 1), [(b, LogOf::Team)]);
}

fn due(r: &impl RegistryRead, now: u64, limit: usize) -> Vec<(AccountId, LogOf)> {
    r.logs_due(UnixTime::from_secs(now), PageLimit::new(limit).unwrap())
        .unwrap()
}
