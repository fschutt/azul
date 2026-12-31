//! Who moved the head of a space, and which key counts for the next move.

use azlin_spaces::{GrantRole, HistoryMode};

use super::super::bed::*;
use super::*;
use crate::testkit::FaultyRead;

fn moves(bed: &Bed) -> Vec<u64> {
    let read = remembered(&bed.reg, &account(), &SPACE);
    let read = read.expect("a registry that answers").list;
    read.iter().map(|moved| moved.entry.number.get()).collect()
}

fn all_from(bed: &Bed) -> u64 {
    let read = remembered(&bed.reg, &account(), &SPACE);
    read.expect("a registry that answers").all_from.get()
}

/// A head goes on by one entry or by many. What lies [`MOVES_KEPT`] back goes, and nothing stays behind for ever.
#[test]
fn the_newest_moves_are_remembered() {
    let mut bed = Bed::new(HistoryMode::Full);
    assert_eq!((moves(&bed), all_from(&bed)), (Vec::new(), 1));
    for number in [3, 7, 8] {
        bed.moves_the_head(ALICE, number);
    }
    // The first move brought three entries at once. No other one came before it.
    assert_eq!((moves(&bed), all_from(&bed)), (vec![3, 7, 8], 1));
    bed.moves_the_head(ALICE, MOVES_KEPT + 6);
    assert_eq!(moves(&bed), [7, 8, MOVES_KEPT + 6]);
    assert_eq!(all_from(&bed), 7);
    bed.moves_the_head(ALICE, 5 * MOVES_KEPT);
    assert_eq!(moves(&bed), [5 * MOVES_KEPT]);
    assert_eq!(all_from(&bed), 4 * MOVES_KEPT + 1);
}

/// A restore has set the files back to entry 3. The next move says so too, if nobody did.
#[test]
fn a_move_to_an_older_entry_forgets_the_newer_ones() {
    let mut bed = Bed::new(HistoryMode::Full);
    for number in [2, 3, 9] {
        bed.moves_the_head(ALICE, number);
    }
    bed.moves_the_head(BOB, 4);
    assert_eq!(moves(&bed), [2, 3, 4]);
}

/// The moves of another space lie beside these.
#[test]
fn the_moves_of_another_space_are_not_touched() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.moves_the_head(ALICE, 2);
    let before = moves(&bed);
    let undone = set_back(&bed.reg, account(), OTHER_SPACE, &UpTo::Nothing);
    assert_eq!(undone, Ok(Vec::new()));
    assert_eq!(moves(&bed), before);
}

/// Nobody can say whether honest work is lost that was written before the oldest move that is remembered.
#[test]
fn a_new_key_names_no_entry_from_before_the_memory() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.moves_the_head(ALICE, 7);
    bed.moves_the_head(ALICE, 2 * MOVES_KEPT);
    let keys = bed.keys_of(2);
    for after in [
        UpTo::Nothing,
        UpTo::Entry(point(7)),
        // Nobody ever wrote this one.
        UpTo::Entry(point(2 * MOVES_KEPT - 1)),
    ] {
        let refused = bed.is_refused(ALICE, rekey(2, after), keys.clone());
        assert_eq!(refused, Refused::NamesOldFiles(no_head()), "{after:?}");
    }
    let newest = UpTo::Entry(point(2 * MOVES_KEPT));
    bed.does(ALICE, rekey(2, newest), keys);
}

/// Dora of another company writes entry 3. She stays, so a key that was made before that is taken: every device takes her entry with it as well. When she is
/// out, the next key names her entry, and the one that does not is refused. It is the same whether Alice takes her out of the space or her company lets her
/// go, and nobody writes into the list of the space for the second.
#[test]
fn a_new_key_goes_by_the_log_of_the_company_of_a_guest() {
    for by_her_company in [false, true] {
        let mut theirs = doras();
        let mut bed = with_dora(&theirs);
        bed.a_guest_moves_the_head(&theirs, DORA, 3);
        let keys = bed.keys_of(2);
        bed.does(ALICE, rekey(2, UpTo::Nothing), keys);

        if by_her_company {
            theirs.takes_out(DORA);
            bed.reads(&theirs, &[FRED]);
        } else {
            bed.does(ALICE, revoke(guest(&theirs, DORA)), Vec::new());
        }
        let keys = bed.keys_of(3);
        let refused = bed.is_refused(ALICE, rekey(3, UpTo::Nothing), keys.clone());
        let old_files = Refused::NamesOldFiles(no_head());
        assert_eq!(refused, old_files, "her company: {by_her_company}");
        bed.does(ALICE, rekey(3, UpTo::Entry(point(3))), keys);
    }
}

/// The account of a guest is not here any more. Nobody can say whether he may still write, and the space gets its new key all the same: it names his entry.
#[test]
fn a_guest_whose_account_is_gone_does_not_stop_the_next_key() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.moves_the_head(ALICE, 1);
    bed.a_guest_moves_the_head(&doras(), DORA, 2);
    let keys = bed.keys_of(2);
    for after in [UpTo::Nothing, UpTo::Entry(point(1))] {
        let refused = bed.is_refused(ALICE, rekey(2, after), keys.clone());
        assert_eq!(refused, Refused::NamesOldFiles(no_head()), "{after:?}");
    }
    bed.does(ALICE, rekey(2, UpTo::Entry(point(2))), keys);
}

/// A laptop has slept over the new key. Its next entry would be sealed with a key that somebody still has who is out.
#[test]
fn a_head_with_an_old_key_hears_of_the_new_one() {
    let mut bed = Bed::before();
    let of = |bed: &Bed, number| key_of_head(&bed.reg, &account(), &SPACE, epoch(number));
    assert_eq!(of(&bed, 1), Ok(KeyOfHead::NoSpace));
    let first = bed.key_for(&person(ALICE), 1);
    bed.does(ALICE, create(HistoryMode::Full), vec![first]);
    bed.lets_in(person(BOB), GrantRole::Editor);
    bed.gets_a_key(UpTo::Nothing);
    assert_eq!(of(&bed, 2), Ok(KeyOfHead::Newest));
    for other in [1, 3] {
        let newest = epoch(2);
        assert_eq!(of(&bed, other), Ok(KeyOfHead::Other { newest }));
    }
}

/// "I cannot read it" is not "there was none".
#[test]
fn a_row_that_cannot_be_read_is_no_answer() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.moves_the_head(ALICE, 2);
    let gone = Some(StoreError::Unavailable);
    let rows = FaultyRead::new(&bed.reg, 1);
    assert_eq!(remembered(&rows, &account(), &SPACE).err(), gone);
    let rows = FaultyRead::new(&bed.reg, 1);
    let head = key_of_head(&rows, &account(), &SPACE, epoch(1));
    assert_eq!(head.err(), gone);
    let rows = FaultyRead::new(&bed.reg, 1);
    let undone = set_back(&rows, account(), SPACE, &UpTo::Nothing);
    assert_eq!(undone.err(), gone);
}
