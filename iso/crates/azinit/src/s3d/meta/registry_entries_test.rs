//! The entries of the signed logs in SQLite. They answer like the registry in memory, and what was written once is
//! never replaced: an entry carries the signatures that every device checks.

use azlin_keys::ChainSeq;
use azlin_regbase::{AccountKind, SpaceId};
use azlin_registry::entries::{each_entry, ENTRIES_PAGE_MOST};
use azlin_registry::testkit::Fixture;
use azlin_registry::{entries_digest, registry_digest, MemRegistry};
use azlin_seams::Hash48;

use super::*;

fn database() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(SCHEMA).unwrap();
    conn
}

/// The accounts and spaces of these tests. The lowest and the highest id are among them: the entries of the one
/// must not run into the entries of the other.
const LOWEST: AccountId = AccountId::from_bytes([0; 16]);
const HIGHEST: AccountId = AccountId::from_bytes([0xff; 16]);
const LOGS: [LogOf; 4] = [
    LogOf::Team,
    LogOf::Space(SpaceId::from_bytes([0; 16])),
    LogOf::Space(SpaceId::from_bytes([5; 16])),
    LogOf::Space(SpaceId::from_bytes([0xff; 16])),
];

fn at(seconds: u64) -> LeaderTime {
    LeaderTime::from_secs(1_800_000_000 + seconds)
}

fn entry(account: AccountId, log: LogOf, seq: u64) -> EntryRow {
    let number = u8::try_from(seq % 251).unwrap();
    EntryRow {
        account,
        key: EntryKey {
            log,
            seq: ChainSeq::new(seq),
        },
        time: at(seq % 1_000),
        hash: Hash48::from_bytes([number; 48]),
        entry: vec![number; 20],
    }
}

/// The entries from the number `from` up to and without `to`, each with the mark behind it.
fn grow(reg: &impl RegistryRead, account: AccountId, log: LogOf, to: u64) -> Vec<Change> {
    let mut mark = reg.log_mark(&account, &log).unwrap();
    let from = reg
        .log_end(&account, &log)
        .unwrap()
        .map_or(0, |row| row.key.seq.get() + 1);
    let mut changes = Vec::new();
    for seq in from..to {
        let row = entry(account, log, seq);
        // behind two of three entries something begins to count later
        let due = (seq % 3 != 1).then(|| at(1_000 - seq));
        let next = LogMark::after(mark.as_ref(), &row, due);
        changes.push(Change::AddEntry(row));
        changes.push(Change::PutLogMark(next.clone()));
        mark = Some(next);
    }
    changes
}

fn numbers(reg: &impl RegistryRead, account: AccountId, log: LogOf) -> Vec<u64> {
    let mut seen = Vec::new();
    each_entry(reg, &account, EntryKey::first_of(log), |row| {
        seen.push(row.key.seq.get());
        Ok::<(), StoreError>(())
    })
    .unwrap();
    seen
}

fn answers_are_the_same(sql: &SqlRegistry<'_>, mem: &MemRegistry) {
    for account in [LOWEST, HIGHEST] {
        assert_eq!(entries_digest(sql, &account), entries_digest(mem, &account));
        for log in LOGS {
            assert_eq!(numbers(sql, account, log), numbers(mem, account, log));
            assert_eq!(sql.log_end(&account, &log), mem.log_end(&account, &log));
            assert_eq!(sql.log_mark(&account, &log), mem.log_mark(&account, &log));
            for seq in [0, 1, 31, 32, 33, 255, 256, 300, u64::MAX] {
                let from = entry(account, log, seq).key;
                assert_eq!(
                    sql.log_entry(&account, &from),
                    mem.log_entry(&account, &from)
                );
                for limit in [1, 7, ENTRIES_PAGE_MOST] {
                    let limit = EntriesLimit::new(limit).unwrap();
                    assert_eq!(
                        sql.entries_page(&account, &from, limit),
                        mem.entries_page(&account, &from, limit)
                    );
                }
            }
        }
    }
    for limit in [1, 3, 1_000] {
        let limit = PageLimit::new(limit).unwrap();
        for seconds in [0, 700, 701, 968, 1_000] {
            assert_eq!(
                sql.logs_due(at(seconds), limit),
                mem.logs_due(at(seconds), limit)
            );
        }
    }
}

/// The numbers go over one byte, because a number that is stored in another order would come back in another order:
/// 256 before 2.
#[test]
fn every_question_about_the_logs_gets_the_answer_of_the_registry_in_memory() {
    let conn = database();
    let mut sql = SqlRegistry::new(&conn);
    let mut mem = MemRegistry::new();
    answers_are_the_same(&sql, &mem);
    let steps = [
        (HIGHEST, LOGS[0], 1),
        (LOWEST, LOGS[1], 32),
        (LOWEST, LOGS[3], 33),
        (HIGHEST, LOGS[2], 3),
        (LOWEST, LOGS[0], 300),
        (HIGHEST, LOGS[0], 65),
    ];
    for (account, log, to) in steps {
        let changes = grow(&mem, account, log, to);
        sql.commit(&changes).unwrap();
        mem.commit(&changes).unwrap();
        answers_are_the_same(&sql, &mem);
    }
    assert_eq!(numbers(&sql, LOWEST, LogOf::Team).len(), 300);
}

/// Anna's phone is taken out: the entry and the row of the phone. When the entry cannot be written, the row is not
/// written either.
#[test]
fn an_entry_and_its_rows_are_written_together_or_not_at_all() {
    let conn = database();
    let mut sql = SqlRegistry::new(&conn);
    let base = Fixture::personal();
    let (account, phone) = (base.account, DeviceId::from_bytes([0x77; 16]));
    let row = Change::PutDevice(base.device_row(account, base.owner, phone, DeviceState::Revoked));
    let account_row = base.account_row(account, AccountKind::Personal);
    sql.commit(&[Change::PutAccount(account_row)]).unwrap();
    sql.commit(&grow(&sql, account, LogOf::Team, 3)).unwrap();
    let before = registry_digest(&sql).unwrap();

    let gap = Change::AddEntry(entry(account, LogOf::Team, 4));
    assert_eq!(sql.commit(&[row.clone(), gap]), Err(StoreError::NotNext));
    assert_eq!(registry_digest(&sql).unwrap(), before);
    assert_eq!(sql.device(&phone), Ok(None));

    let next = Change::AddEntry(entry(account, LogOf::Team, 3));
    sql.commit(&[row, next]).unwrap();
    let state = sql.device(&phone).unwrap().map(|row| row.state);
    assert_eq!(state, Some(DeviceState::Revoked));
    assert_eq!(numbers(&sql, account, LogOf::Team), [0, 1, 2, 3]);
}

#[test]
fn an_entry_that_stands_is_never_replaced_and_no_log_gets_a_gap() {
    let conn = database();
    let mut sql = SqlRegistry::new(&conn);
    let mut mem = MemRegistry::new();
    let first = grow(&mem, LOWEST, LogOf::Team, 3);
    let row = |seq| entry(LOWEST, LogOf::Team, seq);
    // the first entry of a log has the number 0
    let too_late = [Change::AddEntry(row(1))];
    assert_eq!(sql.commit(&too_late), Err(StoreError::NotNext));
    sql.commit(&first).unwrap();
    mem.commit(&first).unwrap();

    let mut other = row(1);
    other.entry = vec![9; 20];
    let refused = [
        // another entry at a place that is taken, and the same entry once more
        vec![other],
        vec![row(2)],
        vec![row(4)],
        vec![row(4), row(3)],
        vec![row(3), row(3)],
        // after this place comes no other
        vec![row(u64::MAX)],
    ];
    for rows in refused {
        let changes: Vec<Change> = rows.into_iter().map(Change::AddEntry).collect();
        assert_eq!(sql.commit(&changes), Err(StoreError::NotNext));
        assert_eq!(mem.commit(&changes), Err(StoreError::NotNext));
        answers_are_the_same(&sql, &mem);
    }

    let mut long = row(3);
    long.entry = vec![0; ENTRY_LENGTH_MOST + 1];
    let too_large = Err(StoreError::TooLarge("a log entry"));
    assert_eq!(sql.commit(&[Change::AddEntry(long.clone())]), too_large);
    long.entry.pop();
    sql.commit(&[Change::AddEntry(long.clone())]).unwrap();
    assert_eq!(sql.log_end(&LOWEST, &LogOf::Team), Ok(Some(long)));
}

/// A question that the database did not answer is an error. "This log has no entry" would let the next entry begin
/// the log anew.
#[test]
fn a_log_that_cannot_be_read_is_an_error_and_not_an_empty_one() {
    let conn = database();
    let mut sql = SqlRegistry::new(&conn);
    sql.commit(&grow(&sql, LOWEST, LogOf::Team, 2)).unwrap();

    // a row that lies in the log of somebody else
    let theirs = entry(HIGHEST, LogOf::Team, 1);
    conn.execute(
        "update reg_log_entry set row = ?1 where id = ?2",
        params![to_vec(&theirs), entry_id(&LOWEST, &theirs.key)],
    )
    .unwrap();
    let damaged = StoreError::Corrupt("reg_log_entry");
    let next = [Change::AddEntry(entry(LOWEST, LogOf::Team, 2))];
    assert_eq!(sql.log_entry(&LOWEST, &theirs.key), Err(damaged));
    assert_eq!(sql.log_end(&LOWEST, &LogOf::Team), Err(damaged));
    assert_eq!(sql.commit(&next), Err(damaged));

    conn.execute_batch("drop table reg_log_entry; drop table reg_log_mark")
        .unwrap();
    let gone = StoreError::Unavailable;
    let from = EntryKey::first_of(LogOf::Team);
    assert_eq!(sql.log_entry(&LOWEST, &from), Err(gone));
    assert_eq!(sql.log_end(&LOWEST, &LogOf::Team), Err(gone));
    let page = sql.entries_page(&LOWEST, &from, EntriesLimit::MAX);
    assert_eq!(page, Err(gone));
    assert_eq!(sql.log_mark(&LOWEST, &LogOf::Team), Err(gone));
    assert_eq!(sql.logs_due(at(0), PageLimit::MAX), Err(gone));
    assert_eq!(sql.commit(&next), Err(gone));
}
