//! Which drive a computer takes when it cannot read the list of every space.

use azlin_client::signed_in::BadList;
use azlin_seams::ChainSeq;

use super::*;

const HERS: SpaceId = SpaceId::from_bytes([1; 16]);
const TEAM: SpaceId = SpaceId::from_bytes([2; 16]);

/// An entry of a newer program, or one that goes by something that did not come yet.
fn not_read(space: SpaceId) -> Fault {
    Fault::BadList {
        list: List::Space(space),
        why: BadList::NotReadSoFar { at: ChainSeq::MIN },
    }
}

/// Anna comes back with her paper. RED when the folder of her team becomes her drive, because the list of her own one could not be read: she would think
/// that her files are gone.
#[test]
fn another_folder_never_takes_the_place_of_her_drive() {
    let mut found = Found::default();
    found.takes(TEAM, Ok(Some(SpaceKind::Team))).unwrap();
    found.takes(HERS, Err(not_read(HERS))).unwrap();
    assert_eq!(found.beside(&[]), Err(not_read(HERS)));
}

/// RED when one folder that cannot be read keeps her from her own files.
#[test]
fn one_folder_that_cannot_be_read_does_not_close_the_others() {
    let comes = || {
        let mut found = Found::default();
        found.takes(TEAM, Err(not_read(TEAM))).unwrap();
        found
    };
    let mut found = comes();
    found.takes(HERS, Ok(Some(SpaceKind::Root))).unwrap();
    assert_eq!(found.beside(&[]), Ok(vec![HERS]));
    // Her drive is known since yesterday.
    assert_eq!(comes().beside(&[HERS]), Ok(Vec::new()));
}

/// Somebody who shows her two histories of a folder is no folder that has to wait. RED when that is passed over, or a server that says nothing.
#[test]
fn an_alarm_and_a_silent_storage_end_the_look() {
    let alarm = Fault::BadList {
        list: List::Space(TEAM),
        why: BadList::TwoHistories { at: ChainSeq::MIN },
    };
    assert_eq!(Found::default().takes(TEAM, Err(alarm.clone())), Err(alarm));
    let silent = Fault::NoAnswer(NotDone::NoRightAnyMore);
    assert_eq!(
        Found::default().takes(TEAM, Err(silent.clone())),
        Err(silent)
    );
}
