//! What is left of a long history.

use azlin_seams::Hash48;

use super::{Comes, Found, History, Passed, KEPT_IN_A_ROW};
use crate::names::{EntryName, EntryNumber, Replaced};

fn hash(number: u64) -> Hash48 {
    let mut bytes = [0; 48];
    bytes[..8].copy_from_slice(&number.to_be_bytes());
    Hash48::from_bytes(bytes)
}

fn number(number: u64) -> EntryNumber {
    EntryNumber::new(number).unwrap()
}

/// A history with so many entries, numbered from 1. Every hundredth one is a checkpoint.
fn passed(entries: u64) -> History {
    let mut history = History::default();
    for at in 1..=entries {
        let found = Found {
            number: number(at),
            name: EntryName::from_bytes([0; EntryName::LEN]),
            replaced: Replaced::Nothing,
            stays: at % 100 == 0,
        };
        history.add(hash(at), Some(found), Comes::Next);
        history.thin_out();
    }
    history
}

/// The entries that are left of one kind, as distances from the newest one, the nearest first.
fn far_back(history: &History, stays: bool) -> Vec<u64> {
    let newest = history.passed.last().unwrap().rank;
    let of_this_kind = |it: &&Passed| it.read.unwrap().stays == stays;
    let kept = history.passed.iter().rev().filter(of_this_kind);
    kept.map(|it| newest - it.rank)
        .filter(|back| *back >= KEPT_IN_A_ROW)
        .collect()
}

#[test]
fn of_a_long_history_single_entries_stay_each_at_most_twice_as_far_back() {
    let history = passed(100_000);
    let newest = history.passed.last().unwrap().rank;
    let mut last_ones = history.passed.iter().rev().map(|it| newest - it.rank);
    assert!((0..KEPT_IN_A_ROW).all(|back| last_ones.next() == Some(back)));
    for stays in [false, true] {
        let kept = far_back(&history, stays);
        assert!(kept.len() < 30, "{kept:?}");
        for pair in kept.windows(2) {
            assert!(pair[1] <= 2 * pair[0], "{kept:?}");
        }
    }
    // The first entry of all, and the first checkpoint.
    assert_eq!(far_back(&history, false).last(), Some(&newest));
    assert_eq!(far_back(&history, true).last(), Some(&(newest - 99)));
}

#[test]
fn only_without_a_gap_the_note_says_that_an_entry_is_missing() {
    let history = passed(1_000);
    // 744 has 256 entries after it.
    assert!(history.would_have(number(745)));
    assert!(history.would_have(number(1_000)));
    let kept = far_back(&history, false);
    assert!(kept.len() > 1);
    let far = 1_000 - kept[1];
    assert!(history.has(&hash(far)));
    assert!(!history.would_have(number(far)));
}
