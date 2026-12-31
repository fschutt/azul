//! The two places that a new key of a space names (planning/architecture.md section 5.6): the last entry
//! of the space's log that its author had seen, and how far the author had read the log of the team.
//! Whoever was taken out keeps the old key, and nothing that he writes with it after these places counts.

mod common;

use azlin_seams::{AccountKind, Hash48, RestoreEpoch};
use azlin_space_log::{EntryNumber, KeyChange, LogPoint, Position};
use azlin_spaces::{HistoryMode, Place, SpaceKind, SpaceRefusal, SpaceRole, UpTo};
use common::*;

fn created() -> World {
    World::created(AccountKind::Team, SpaceKind::Shared, HistoryMode::Full)
}

/// The entry `number` of the space's log; two fills are two different entries.
fn entry(number: u64, fill: u8) -> UpTo {
    UpTo::Entry(LogPoint {
        number: EntryNumber::new(number).expect("entries begin with 1"),
        hash: Hash48::from_bytes([fill; 48]),
    })
}

#[test]
fn a_new_key_is_kept_with_the_two_places_that_it_names() {
    let mut w = created();
    assert!(
        w.state.key_changes().is_empty(),
        "the first key names nothing"
    );
    w.do_by(1, grant_op(m(5), SpaceRole::Editor));
    w.account.leaves(5, 41);
    w.do_by(1, rekey_after(2, 2, entry(100, 1)));
    w.account.took_out(57, vec![m(9)]);
    w.do_by(1, rekey_after(3, 3, entry(100, 1)));
    let hash_in_the_list = |number: u64| {
        let entry = w.state.chain().get(seq(number));
        entry.expect("an entry of the list").hash()
    };
    let change = |n: u32, space_chain: u64, team_log: u64| KeyChange {
        epoch: epoch(n),
        at: Position {
            space_chain: Place {
                seq: seq(space_chain),
                hash: hash_in_the_list(space_chain),
                restores: RestoreEpoch::ZERO,
            },
            team_log: w.account.log.place(team_log),
        },
        after: entry(100, 1),
    };
    assert_eq!(w.state.key_changes(), [change(2, 2, 41), change(3, 3, 57)]);
}

/// Bob (5) leaves the team with entry 41. A manager who has read only 40 entries makes a new key. With it
/// Bob could go on writing under the place 40, so nobody takes it.
#[test]
fn a_new_key_from_before_a_removal_is_refused() {
    let mut w = created();
    w.do_by(1, grant_op(m(5), SpaceRole::Editor));
    w.account.leaves(5, 41);
    let refused = |w: &mut World, place: u64, taken_out: u64| {
        w.names(place);
        let named = w.account.log.place(place);
        assert_eq!(
            w.refused_by(1, rekey_after(2, 2, UpTo::Nothing)),
            SpaceRefusal::TakenOutAfterThePlace {
                named,
                taken_out: seq(taken_out),
            }
        );
    };
    refused(&mut w, 40, 41);
    refused(&mut w, 0, 41);

    // Carol (7) had her right through a group, and leaves only the group.
    w.account.put_in_groups(7, &[2]);
    w.named = None;
    w.do_by(1, grant_op(g(2), SpaceRole::Viewer));
    w.account.took_out(50, vec![g(2)]);
    refused(&mut w, 41, 50);

    // Dave (8) never had a right here, and the space has ended the right of Erin (9) itself.
    w.named = None;
    w.do_by(1, grant_op(m(9), SpaceRole::Editor));
    w.do_by(1, revoke_op(m(9)));
    w.account.leaves(8, 60);
    w.account.leaves(9, 61);
    refused(&mut w, 49, 50);
    w.names(50);
    w.do_by(1, rekey_after(2, 2, UpTo::Nothing));
}

/// A device that has read the log of the team up to 12 is shown a key that names 13. It cannot know
/// whether somebody was taken out there, so it says that and reads on.
#[test]
fn a_new_key_that_names_an_unread_place_is_not_judged() {
    let mut w = created();
    w.account.log.newest = seq(12);
    w.names(13);
    let key = rekey_after(2, 2, UpTo::Nothing);
    let named = w.account.log.place(13);
    assert_eq!(
        w.refused_by(1, key.clone()),
        SpaceRefusal::TeamLogNotRead { named }
    );
    w.account.log.newest = seq(13);
    w.do_by(1, key);
}

/// A manager signs that he has read entry 12 with a hash that this entry never had. Either the server showed
/// him another log, or he made the place up; in both cases nobody can say what he knew.
#[test]
fn a_new_key_that_names_an_entry_of_another_log_is_refused() {
    let mut w = created();
    w.account.log.newest = seq(12);
    let named = Place {
        seq: seq(12),
        hash: hash_of_fill(0x5A),
        restores: RestoreEpoch::ZERO,
    };
    w.named = Some(named);
    assert_eq!(
        w.refused_by(1, rekey_after(2, 2, UpTo::Nothing)),
        SpaceRefusal::AnotherTeamLog { named }
    );
}

#[test]
fn a_later_key_names_no_earlier_entry() {
    let mut w = created();
    // The space may have had no entry yet, and the key after it names the first one.
    w.do_by(1, rekey_after(2, 2, UpTo::Nothing));
    w.do_by(1, rekey_after(3, 3, entry(10, 1)));
    for named in [entry(9, 1), entry(10, 2), UpTo::Nothing] {
        assert_eq!(
            w.refused_by(1, rekey_after(4, 4, named)),
            SpaceRefusal::EntryBeforeTheLastKey {
                named,
                last: entry(10, 1),
            }
        );
    }
    // Nobody wrote since: the same entry. Or somebody did.
    w.do_by(1, rekey_after(4, 4, entry(10, 1)));
    w.do_by(1, rekey_after(5, 5, entry(11, 3)));
}
