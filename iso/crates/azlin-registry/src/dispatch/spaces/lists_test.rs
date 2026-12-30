//! A member list that is read again is the one that was worked out when its entries came.

use azlin_space_log::UpTo;
use azlin_spaces::{GrantRole, HistoryMode};

use super::super::bed::*;
use super::*;
use crate::space_rows::SpaceRowOf;
use crate::store::{Change, RegistryStore};
use crate::testkit::FaultyRead;

fn mark(bed: &Bed) -> LogMark {
    let mark = bed.reg.log_mark(&account(), &LogOf::Space(SPACE));
    mark.expect("a registry that answers").expect("a space")
}

/// A server has the states of the last lists in its memory. A list that has gone on since is not among them.
#[test]
fn a_state_is_found_by_its_whole_list() {
    let mut bed = Bed::new(HistoryMode::Full);
    let old = mark(&bed);
    let memory = RecentSpaces::new(100);
    let first = list_now(&bed.reg, &memory, &account(), &SPACE);
    let first = first.expect("a list that can be read").expect("a space");
    assert!(memory
        .at(&old)
        .is_some_and(|kept| Arc::ptr_eq(&kept, &first)));
    bed.lets_in(person(BOB), GrantRole::Viewer);
    assert!(memory.at(&mark(&bed)).is_none());
    let now = list_now(&bed.reg, &memory, &account(), &SPACE);
    let now = now.expect("a list that can be read").expect("a space");
    assert_eq!(now.state_hash(), bed.list().state_hash());
}

/// The memory has room for a number of entries. The list that was asked for longest ago goes.
#[test]
fn a_full_memory_forgets_the_oldest_list() {
    let bed = Bed::new(HistoryMode::Full);
    let list = bed.list();
    let marks: Vec<LogMark> = (0..4)
        .map(|n| LogMark {
            run: azlin_seams::Hash48::from_bytes([n; 48]),
            ..mark(&bed)
        })
        .collect();
    // Each list has one entry, and counts as two.
    let memory = RecentSpaces::new(6);
    for mark in &marks[..3] {
        memory.keep(mark, Arc::clone(&list));
    }
    assert!(memory.at(&marks[0]).is_some(), "and it was asked for now");
    memory.keep(&marks[3], list);
    let kept: Vec<bool> = marks.iter().map(|mark| memory.at(mark).is_some()).collect();
    assert_eq!(kept, [true, false, true, true]);
}

/// An account without this space, and an account with a list that cannot be read, are two answers.
#[test]
fn a_list_that_cannot_be_read_is_not_empty() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(person(BOB), GrantRole::Viewer);
    bed.gets_a_key(UpTo::Nothing);
    let none = list_now(&bed.reg, &NoMemory, &account(), &OTHER_SPACE);
    assert!(matches!(none, Ok(None)));
    let mut nth = 1;
    loop {
        let rows = FaultyRead::new(&bed.reg, nth);
        let said = list_now(&rows, &NoMemory, &account(), &SPACE);
        if rows.calls() < nth {
            assert!(matches!(said, Ok(Some(_))));
            break;
        }
        assert_eq!(said.err(), Some(StoreError::Unavailable), "read {nth}");
        nth += 1;
    }
    assert!(nth > 3, "{nth} reads");
}

/// When an entry came, the group found out from when on it counts, and wrote that beside it. Nobody works it out a second time by the rules of
/// today: a passkey that said yes then can be gone since.
#[test]
fn an_entry_counts_as_it_was_judged_when_it_came() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(person(BOB), GrantRole::Viewer);
    let bobs = ChainSeq::new(1);
    let row = took(&bed.reg, &account(), &SPACE, bobs).expect("the row of the entry");
    let tomorrow = Took {
        judged: azlin_spaces::Judged {
            counts_from: at(bed.now + A_DAY),
            ..row.judged
        },
        ..row
    };
    let row = Change::PutSpaceRow(SpaceRowOf {
        account: account(),
        fact: SpaceFact::Took(SPACE, tomorrow),
    });
    bed.reg.commit(&[row]).expect("a row that fits");
    let list = list_now(&bed.reg, &NoMemory, &account(), &SPACE);
    let list = list.expect("a list that can be read").expect("a space");
    assert!(list.grant(&person(BOB)).is_none());
    assert_eq!(list.waiting().count(), 1);
}
