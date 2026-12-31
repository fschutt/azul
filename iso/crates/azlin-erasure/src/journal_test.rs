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

fn out(account_number: u8, who: Who, entry: Option<u64>, day: u64) -> Out {
    Out {
        account: account(account_number),
        who,
        entry,
        day: DayStart::of(at_day(day)),
    }
}

const PHONE: Who = Who::Device(DeviceId::from_bytes([7; 16]));
const BOB: Who = Who::Member(MemberId::from_bytes([7; 16]));
const A_KEY: Who = Who::Delegate(KeyHalf::from_bytes([7; 16]));

/// The set of ways back of Anna in this account. `restore` is the one that its entry names.
fn ways(account_number: u8, restore: u64, number: u32, day: u64) -> Ways {
    Ways {
        account: account(account_number),
        member: MemberId::from_bytes([7; 16]),
        set: SetOfWays::new(
            RestoreEpoch::new(restore),
            Epoch::new(number).expect("a number from 1 on"),
        ),
        day: DayStart::of(at_day(day)),
    }
}

/// The bytes of a file with these lines, whatever they are, and a hash that fits.
fn file(count: u64, lines: &[[u8; LINE_LEN]]) -> Vec<u8> {
    let mut text = HEAD.to_vec();
    text.extend_from_slice(&count.to_be_bytes());
    text.extend_from_slice(&lines.concat());
    let hash = hash48(HASH_DOMAIN, &[&text]);
    text.extend_from_slice(hash.as_bytes());
    text
}

fn raw(kind: u8, account: u8, who: u8, secs: u64) -> [u8; LINE_LEN] {
    let mut out = [0; LINE_LEN];
    out[0] = kind;
    out[1..17].fill(account);
    out[17..33].fill(who);
    out[41..].copy_from_slice(&secs.to_be_bytes());
    out
}

#[test]
fn a_file_is_read_as_it_was_written() {
    let empty = Journal::default();
    assert_eq!(empty.to_bytes().len(), 16 + 8 + 48);
    assert_eq!(Journal::from_bytes(&empty.to_bytes()), Ok(empty));
    let mut all = journal(&[line(9, 0, 3), line(1, u64::MAX, 0), line(4, 7, 900)]);
    let outs = [
        out(2, PHONE, Some(12), 4),
        out(2, BOB, None, 5),
        out(2, A_KEY, Some(3), 6),
        out(5, PHONE, Some(u64::MAX), 1),
    ];
    for line in outs {
        all.add_out(line);
    }
    let sets = [ways(2, 0, 1, 4), ways(5, 1_900_000_000, u32::MAX, 5)];
    for line in sets {
        all.add_ways(line);
    }
    let bytes = all.to_bytes();
    assert_eq!(bytes.len(), 16 + 8 + 9 * LINE_LEN + 48);
    assert_eq!(Journal::from_bytes(&bytes).as_ref(), Ok(&all));
    let order: Vec<AccountId> = all.lines().map(|line| line.account).collect();
    assert_eq!(order, [account(1), account(4), account(9)]);
    assert_eq!(all.outs().copied().collect::<Vec<Out>>(), outs);
    assert_eq!(all.ways().copied().collect::<Vec<Ways>>(), sets);
}

/// The restore is a second since 1970, and the number of the set starts anew behind it. No set has the number 0.
#[test]
fn a_set_of_today_is_later_than_each_one_from_before_the_restore() {
    let of = |restore, number| ways(1, restore, number, 0).set;
    let rises = [of(0, 1), of(0, 2), of(0, u32::MAX), of(7, 1), of(8, 1)];
    assert!(rises.is_sorted_by(|one, next| one < next));
    for set in rises {
        assert_eq!(SetOfWays::from_number(set.number()), Some(set));
    }
    // a restore that no clock gives does not become an early one
    assert!(of(u64::MAX, 1) > of(8, 1));
    for number in [0, 7 << 32] {
        assert_eq!(SetOfWays::from_number(number), None);
    }
}

/// The lost code was in set 1. Somebody puts the files of two days together, and set 2 counts, whichever file he reads first.
#[test]
fn the_later_set_of_ways_counts() {
    let (first, second) = (ways(1, 0, 1, 3), ways(1, 0, 2, 5));
    let again = ways(1, 0, 2, 4);
    for lines in [[first, second, again], [again, second, first]] {
        let mut all = Journal::default();
        for line in lines {
            all.add_ways(line);
        }
        assert_eq!(all.ways().copied().collect::<Vec<Ways>>(), [again]);
    }
}

/// Half of a journal would let accounts come back, so a damaged file gives no line at all.
#[test]
fn a_damaged_file_is_no_journal() {
    let mut good = journal(&[line(1, 1, 1), line(2, 2, 2)]);
    good.add_out(out(3, PHONE, None, 1));
    let good = good.to_bytes();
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
    let (first, second) = (raw(1, 1, 0, day), raw(1, 2, 0, day));
    assert!(Journal::from_bytes(&file(2, &[first, second])).is_ok());
    let fault =
        |count, lines: &[[u8; LINE_LEN]]| Journal::from_bytes(&file(count, lines)).unwrap_err();
    assert_eq!(fault(3, &[first, second]), JournalFault::Length);
    assert_eq!(fault(1, &[first, second]), JournalFault::Length);
    assert_eq!(fault(u64::MAX, &[]), JournalFault::Length);
    assert_eq!(fault(1 << 59, &[]), JournalFault::Length);
    assert_eq!(fault(2, &[first, first]), JournalFault::Order(2));
    let wrong = [first, raw(1, 3, 0, day), second];
    assert_eq!(fault(3, &wrong), JournalFault::Order(3));
    assert_eq!(fault(2, &[first, raw(1, 2, 0, 7)]), JournalFault::Day(2));
    // an erased account with somebody in the line, ways back without a number of their set, and a kind of a later release
    assert_eq!(fault(1, &[raw(1, 1, 1, day)]), JournalFault::Kind(1));
    assert_eq!(fault(2, &[first, raw(4, 1, 1, day)]), JournalFault::Kind(2));
    assert_eq!(fault(2, &[first, raw(6, 1, 1, day)]), JournalFault::Kind(2));
}

/// When the account is gone, nobody asks any more who was in it. It makes no difference which of the two lines comes first.
#[test]
fn an_erased_account_has_no_other_line() {
    let mut before = Journal::default();
    before.add_out(out(1, PHONE, Some(3), 1));
    before.add_out(out(2, PHONE, Some(4), 1));
    before.add_ways(ways(1, 0, 1, 1));
    before.add_ways(ways(2, 0, 1, 1));
    let after = journal(&[line(1, 5, 2)]);
    let put = |list: [&Journal; 2]| {
        let mut all = Journal::default();
        for journal in list {
            all.add(journal);
        }
        all
    };
    let all = put([&before, &after]);
    assert_eq!(all, put([&after, &before]));
    assert_eq!(all.lines().count(), 1);
    let left: Vec<Out> = all.outs().copied().collect();
    assert_eq!(left, [out(2, PHONE, Some(4), 1)]);
    let left: Vec<Ways> = all.ways().copied().collect();
    assert_eq!(left, [ways(2, 0, 1, 1)]);
}

/// The phone was locked out on Monday without an entry, and the entry came on Tuesday.
#[test]
fn two_lines_about_one_device_are_one() {
    let (monday, tuesday) = (out(1, PHONE, None, 1), out(1, PHONE, Some(9), 2));
    for lines in [[monday, tuesday], [tuesday, monday]] {
        let mut all = Journal::default();
        for line in lines {
            all.add_out(line);
        }
        let left: Vec<Out> = all.outs().copied().collect();
        assert_eq!(left, [out(1, PHONE, Some(9), 1)]);
    }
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
