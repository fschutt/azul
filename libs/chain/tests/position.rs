//! How far two authors had read the member list and the log of the team, compared with each other.
//!
//! Implements planning/architecture.md section 5.13 (what a device refuses).

use azlin_chain::{is_earlier, Position};
use azlin_regbase::Place;
use azlin_seams::{ChainSeq, Hash48, RestoreEpoch};

/// The entry `seq` of a list, read after so many restores. Its hash is `fill`.
fn place(restores: u64, seq: u64, fill: u8) -> Place {
    Place {
        seq: ChainSeq::new(seq),
        hash: Hash48::from_bytes([fill; 48]),
        restores: RestoreEpoch::new(restores),
    }
}

fn at(space_chain: Place, team_log: Place) -> Position {
    Position {
        space_chain,
        team_log,
    }
}

/// Entry 90 after a restore comes after entry 97 from before it: the restore has taken 97 away.
#[test]
fn a_place_from_before_a_restore_is_the_earlier_one() {
    let lost = place(0, 97, 1);
    let new = place(7, 90, 2);
    assert!(is_earlier(&lost, &new));
    assert!(!is_earlier(&new, &lost));
    assert!(!is_earlier(&new, &new));
    let team = place(7, 5, 3);
    assert!(at(new, team).reaches(&at(lost, team)));
    assert!(!at(lost, team).reaches(&at(new, team)));
}

/// Along a log nobody has read less than the ones before him, in neither of the two lists.
#[test]
fn a_position_reaches_another_one_in_both_lists() {
    let [low, high] = [place(0, 4, 4), place(0, 5, 5)];
    assert!(at(high, high).reaches(&at(low, high)));
    assert!(at(low, low).reaches(&at(low, low)));
    assert!(!at(high, low).reaches(&at(low, high)));
    assert!(!at(low, high).reaches(&at(high, low)));
}

/// Eve signs entry 5 with an invented hash. Anna writes after her and names the true one. Anna has not gone back.
#[test]
fn an_invented_hash_makes_nobody_else_go_back() {
    let (invented, right) = (place(0, 5, 0xEE), place(0, 5, 5));
    let team = place(0, 9, 9);
    assert!(at(right, team).reaches(&at(invented, team)));
    // Whose right is looked up at a new key is looked up at the place that the key names.
    let key = at(right, team);
    assert_eq!(at(invented, team).later_of(&key), key);
}

#[test]
fn the_later_place_is_taken_from_each_list() {
    let key = at(place(0, 8, 8), place(0, 20, 20));
    let author = at(place(0, 5, 5), place(7, 3, 3));
    let later = at(key.space_chain, author.team_log);
    assert_eq!(author.later_of(&key), later);
    assert_eq!(
        later.to_string(),
        "8 of the member list and 3 of the team log"
    );
}
