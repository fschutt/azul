//! The entries of the signed logs in the store: an entry is written with its rows or not at all, it is never replaced, a log is read page by
//! page, and two servers that hold different entries have different digests.

use azlin_keys::{ChainSeq, UnixTime};
use azlin_regbase::{AccountId, DeviceId, SpaceId};
use azlin_seams::Hash48;

use crate::canon::{from_slice, to_vec};
use crate::digest::registry_digest;
use crate::entries::{
    each_entry, entries_digest, EntriesLimit, EntryKey, EntryRow, LogOf, ENTRIES_PAGE_MOST,
    ENTRY_LENGTH_MOST,
};
use crate::rows::DeviceState;
use crate::store::{Overlay, RegistryStore};
use crate::testkit::{FaultyRead, Fixture};
use crate::{Change, MemRegistry, RegistryRead, StoreError};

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
    let mut fixture = Fixture::personal();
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
    let fixture = Fixture::personal();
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
