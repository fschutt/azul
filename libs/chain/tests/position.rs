//! How far two authors had read the member list and the log of the team, compared with each other.
//!
//! Implements planning/architecture.md section 5.13 (what a device refuses).

use azlin_chain::Position;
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

/// Bob was taken out with entry 57 of the team log. A restore set the log back to entry 80, so entry 60 is still there. Bob
/// names entry 40 and says that he had heard of the restore. That does not make it a later place than 60.
#[test]
fn a_place_is_no_later_one_because_its_author_knew_a_restore() {
    let team = place(0, 9, 9);
    let (anna, bob) = (at(team, place(0, 60, 6)), at(team, place(7, 40, 4)));
    assert!(!bob.reaches(&anna));
    assert!(anna.reaches(&bob));
    assert_eq!(bob.later_of(&anna), anna);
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
