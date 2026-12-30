//! The file of the journal, and what a line does.

use super::*;
use crate::parts::OncePart;
use crate::steps::Stage;
use crate::testing::{account, at_day};

fn line(number: u8, paper: u64, day: u64) -> Erased {
    Erased {
        account: account(number),
        paper: EntitlementVersion(paper),
        day: DayStart::of(at_day(day)),
    }
}

fn journal(lines: &[Erased]) -> Journal {
    let mut all = Journal::default();
    for line in lines {
        all.add_line(*line);
    }
    all
}

/// The bytes of a file with these lines, whatever they are, and a hash that fits.
fn file(count: u64, lines: &[[u8; 32]]) -> Vec<u8> {
    let mut text = HEAD.to_vec();
    text.extend_from_slice(&count.to_be_bytes());
    text.extend_from_slice(&lines.concat());
    let hash = hash48(HASH_DOMAIN, &[&text]);
    text.extend_from_slice(hash.as_bytes());
    text
}

fn raw(account: u8, secs: u64) -> [u8; 32] {
    let mut out = [0; 32];
    out[..16].fill(account);
    out[24..].copy_from_slice(&secs.to_be_bytes());
    out
}

#[test]
fn a_file_is_read_as_it_was_written() {
    let empty = Journal::default();
    assert_eq!(empty.to_bytes().len(), 16 + 8 + 48);
    assert_eq!(Journal::from_bytes(&empty.to_bytes()), Ok(empty));
    let three = journal(&[line(9, 0, 3), line(1, u64::MAX, 0), line(4, 7, 900)]);
    let bytes = three.to_bytes();
    assert_eq!(bytes.len(), 16 + 8 + 3 * 32 + 48);
    assert_eq!(Journal::from_bytes(&bytes).as_ref(), Ok(&three));
    let order: Vec<AccountId> = three.lines().map(|line| line.account).collect();
    assert_eq!(order, [account(1), account(4), account(9)]);
}

/// Half of a journal would let accounts come back, so a damaged file gives no line at all.
#[test]
fn a_damaged_file_is_no_journal() {
    let good = journal(&[line(1, 1, 1), line(2, 2, 2)]).to_bytes();
    for place in 0..good.len() {
        let mut bad = good.clone();
        bad[place] ^= 1;
        assert!(Journal::from_bytes(&bad).is_err(), "byte {place}");
        assert!(
            Journal::from_bytes(&good[..place]).is_err(),
            "cut at {place}"
        );
    }
    let mut longer = good;
    longer.push(0);
    assert!(Journal::from_bytes(&longer).is_err());
}

#[test]
fn a_file_with_a_good_hash_is_checked_too() {
    let day = 86_400;
    assert!(Journal::from_bytes(&file(2, &[raw(1, day), raw(2, day)])).is_ok());
    let fault = |count, lines: &[[u8; 32]]| Journal::from_bytes(&file(count, lines)).unwrap_err();
    assert_eq!(fault(3, &[raw(1, day), raw(2, day)]), JournalFault::Length);
    assert_eq!(fault(1, &[raw(1, day), raw(2, day)]), JournalFault::Length);
    assert_eq!(fault(u64::MAX, &[]), JournalFault::Length);
    // 2 to the power of 59 lines have 2 to the power of 64 bytes.
    assert_eq!(fault(1 << 59, &[]), JournalFault::Length);
    let twice = [raw(1, day), raw(1, day)];
    assert_eq!(fault(2, &twice), JournalFault::Order(2));
    let wrong = [raw(1, day), raw(3, day), raw(2, day)];
    assert_eq!(fault(3, &wrong), JournalFault::Order(3));
    assert_eq!(fault(2, &[raw(1, day), raw(2, 7)]), JournalFault::Day(2));
}

#[test]
fn journals_put_together_in_any_order_are_the_same() {
    let a = journal(&[line(1, 5, 10), line(2, 1, 1)]);
    let b = journal(&[line(1, 3, 8), line(3, 1, 1)]);
    let put = |list: [&Journal; 3]| {
        let mut all = Journal::default();
        for journal in list {
            all.add(journal);
        }
        all
    };
    let all = put([&a, &b, &a]);
    assert_eq!(all, put([&b, &a, &b]));
    assert_eq!(all.lines().count(), 3);
    // The higher version, so that no paper of the two is new, and the first day.
    assert_eq!(all.line(&account(1)), Some(&line(1, 5, 8)));
}

#[test]
fn a_paper_from_before_the_deletion_is_old() {
    let erased = line(1, 5, 1);
    let is = |version| erased.paper_is(EntitlementVersion(version));
    assert_eq!([is(0), is(4), is(5)], [Paper::Old; 3]);
    assert_eq!(is(6), Paper::New);
}

#[test]
fn a_line_closes_an_account_that_has_rows() {
    let erased = line(1, 5, 1);
    let under_way = Erasing {
        account: account(1),
        stage: Stage::Once(OncePart::FIRST),
    };
    let (line, under_way) = (Some(&erased), Some(&under_way));
    assert_eq!(standing(None, None, There::Yes), Ok(Standing::NotErased));
    assert_eq!(standing(None, None, There::No), Ok(Standing::NotErased));
    assert_eq!(standing(line, None, There::Yes), Ok(Standing::SetAside));
    assert_eq!(standing(line, None, There::No), Ok(Standing::Gone));
    for row in [There::Yes, There::No] {
        assert_eq!(standing(line, under_way, row), Ok(Standing::Erasing));
        assert_eq!(standing(None, under_way, row), Err(NoLine));
    }
}
