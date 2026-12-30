//! Every entry of a member list says how far its author had read the log of the team (planning/architecture.md
//! section 5.9). An entry that gives a right is refused when somebody whom it gives something was taken out
//! after that place; one that takes away never is; and a place that is not there is refused with every entry.
//!
//! Each story is told twice: on a log that only grew, and on one of a server that was set back to a copy. In
//! the second world the log had 80 entries, the copy ends with entry 60, and new entries were written since.

mod common;

use azlin_known::Read;
use azlin_seams::{AccountKind, RestoreEpoch};
use azlin_spaces::{
    GrantRole, GrantTo, HistoryMode, Keep, LockRule, Payer, Place, SpaceKind, SpaceOp,
    SpaceRefusal, SpaceRole, TakenOut, UpTo,
};
use common::*;

fn created() -> World {
    let mut w = World::created(AccountKind::Team, SpaceKind::Shared, HistoryMode::Full);
    w.account.log.newest = seq(60);
    w
}

/// The same space on a server that was set back.
fn set_back() -> World {
    let mut w = created();
    w.account.log.newest = seq(80);
    w.account.log.is_restored_to(60);
    w.restore = RestoreEpoch::new(1);
    w
}

fn both() -> [World; 2] {
    [created(), set_back()]
}

fn too_early(named: Place, taken_out: u64) -> SpaceRefusal {
    SpaceRefusal::TakenOutAfterThePlace {
        named,
        taken_out: seq(taken_out),
    }
}

/// Bob (7) leaves the group 2 with entry 61. The phone of Anna (1) has read only 60 entries when it makes the
/// group editor. With that place Bob could go on writing under the place 60, where he was in the group.
#[test]
fn a_grant_from_before_the_loss_is_refused_and_made_again() {
    for mut w in both() {
        w.account.took_out(61, vec![g(2)]);
        w.names(60);
        let named = w.account.log.place(60);
        let grant = grant_op(g(2), SpaceRole::Editor);
        assert_eq!(w.refused_by(1, grant.clone()), too_early(named, 61));
        // The loss of somebody else says nothing about this grant.
        w.do_by(1, grant_op(g(3), SpaceRole::Editor));
        // The phone reads on and makes the entry again.
        w.names(61);
        w.do_by(1, grant);
    }
}

/// The same with the member himself, with a request that lets an uploader send more, and with the first
/// manager of a new space.
#[test]
fn whatever_gives_something_asks_who_was_taken_out() {
    for mut w in both() {
        w.do_by(1, grant_op(m(7), SpaceRole::Viewer));
        w.account.took_out(61, vec![m(7), g(2)]);
        w.names(60);
        let named = w.account.log.place(60);
        // More room for an editor, the right to write for a viewer, a new right for somebody without one.
        assert_eq!(
            w.refused_by(1, grant_op(m(7), SpaceRole::Editor)),
            too_early(named, 61)
        );
        assert_eq!(
            w.refused_by(1, rekey_op(2, 2)),
            too_early(named, 61),
            "he reads in the space, so he would get the new key"
        );
        w.named = None;
        w.do_by(
            1,
            grant_full(m(8), SpaceRole::Editor, Some(500), Payer::Owner),
        );
        w.account.took_out(62, vec![m(8)]);
        w.names(61);
        let named = w.account.log.place(61);
        for cap in [None, Some(501)] {
            assert_eq!(
                w.refused_by(1, grant_full(m(8), SpaceRole::Editor, cap, Payer::Owner)),
                too_early(named, 62)
            );
        }
        for cap in [Some(499), Some(500)] {
            assert!(w
                .admit_by(1, grant_full(m(8), SpaceRole::Editor, cap, Payer::Owner))
                .is_ok());
        }
    }
    let mut w = World::new(AccountKind::Team);
    w.account.took_out(3, vec![m(5)]);
    w.names(2);
    let named = w.account.log.place(2);
    assert_eq!(
        w.refused_by(1, create_op(SpaceKind::Shared, HistoryMode::Full, 5, 1)),
        too_early(named, 3)
    );
    w.names(3);
    w.do_by(1, create_op(SpaceKind::Shared, HistoryMode::Full, 5, 1));
}

/// A manager whose phone was off for a week takes Eve out. It does not matter that others were taken out of
/// the team in the meantime, and she herself among them.
#[test]
fn a_removal_is_never_refused_for_its_place() {
    for mut w in both() {
        w.do_by(1, grant_op(m(7), SpaceRole::Editor));
        w.account.leaves(7, 61);
        w.account.took_out(62, vec![g(2)]);
        w.names(3);
        w.do_by(1, revoke_op(m(7)));
    }
}

#[test]
fn making_an_editor_a_viewer_is_taken_with_an_old_place() {
    for mut w in both() {
        w.do_by(1, grant_op(m(7), SpaceRole::Editor));
        w.do_by(1, grant_op(m(8), SpaceRole::Manager));
        w.account.took_out(61, vec![m(7), m(8)]);
        w.names(60);
        w.do_by(1, grant_op(m(7), SpaceRole::Viewer));
        // From an editor to somebody who only sends files to one request: he may do less.
        w.do_by(1, grant_op(m(8), SpaceRole::Uploader));
        // And back again is something new.
        let named = w.account.log.place(60);
        for (n, role) in [(7, SpaceRole::Editor), (8, SpaceRole::Viewer)] {
            assert_eq!(w.refused_by(1, grant_op(m(n), role)), too_early(named, 61));
        }
    }
}

/// A place that the log does not have yet, or that has another entry in it, says that the author knew
/// something that nobody can look up. If it counted once, nobody could say any more who may write.
#[test]
fn an_invented_place_is_refused_with_a_removal_too() {
    for mut w in both() {
        w.do_by(1, grant_op(m(7), SpaceRole::Editor));
        let orders = [
            revoke_op(m(7)),
            grant_op(m(7), SpaceRole::Viewer),
            grant_op(m(8), SpaceRole::Viewer),
            history_op(HistoryMode::Forward),
            rekey_op(2, 2),
        ];
        let ahead = w.account.log.place(9_000);
        let other = Place {
            hash: hash_of_fill(0x5A),
            ..w.account.log.place(60)
        };
        for order in orders {
            w.named = Some(ahead);
            assert_eq!(
                w.refused_by(1, order.clone()),
                SpaceRefusal::TeamLogNotRead { named: ahead }
            );
            w.named = Some(other);
            assert_eq!(
                w.refused_by(1, order.clone()),
                SpaceRefusal::AnotherTeamLog { named: other }
            );
        }
    }
}

/// The log had 80 entries when the author read it, and the copy to which the servers were set back ends with
/// entry 60. What he had read is gone.
#[test]
fn a_place_that_went_with_a_restore_stops_only_what_gives() {
    let mut w = set_back();
    let mut before_the_restore = FakeLog::first();
    before_the_restore.newest = seq(80);
    w.do_by(1, grant_op(m(7), SpaceRole::Editor));
    let lost = before_the_restore.place(75);
    w.named = Some(lost);
    assert_eq!(
        w.refused_by(1, grant_op(m(8), SpaceRole::Viewer)),
        SpaceRefusal::TeamLogLost { named: lost }
    );
    w.do_by(1, grant_op(m(7), SpaceRole::Viewer));
    w.do_by(1, revoke_op(m(7)));
    // What the copy has is there, whoever read it before the restore or after it.
    w.named = Some(before_the_restore.place(60));
    w.do_by(1, grant_op(m(8), SpaceRole::Viewer));
}

/// The log of the team cannot be read, for example because a disk is damaged. That says nothing about anybody.
#[test]
fn a_log_without_an_answer_is_no_verdict() {
    let mut w = created();
    w.account.log_is_damaged = true;
    assert_eq!(
        w.refused_by(1, history_op(HistoryMode::Forward)),
        SpaceRefusal::TeamLogUnreadable
    );
}

/// In a company with 20,000 people somebody leaves every minute. The device reads the log, and before the
/// entry has arrived the next one has left. It reads on and makes the entry again at once, and that one is
/// taken. Leavers who have nothing to do with the grant do not even make it wait.
#[test]
fn in_a_large_company_a_grant_gets_through() {
    for mut w in both() {
        let mut place = 60;
        for round in 0..50u8 {
            // Everybody is in the group 1, and so every leaver is a loss of it.
            place += 1;
            w.account.took_out(place, vec![m(200), g(1)]);
            w.names(place);
            place += 1;
            w.account.took_out(place, vec![m(201), g(1)]);
            // One grant for a person goes in at the first try.
            w.do_by(
                1,
                grant_op(
                    m(7),
                    if round % 2 == 0 {
                        SpaceRole::Editor
                    } else {
                        SpaceRole::Viewer
                    },
                ),
            );
            // One for everybody at the second.
            let to_all = grant_op(
                g(1),
                if round == 0 {
                    SpaceRole::Viewer
                } else {
                    SpaceRole::Editor
                },
            );
            if round < 2 {
                let named = w.account.log.place(place - 1);
                assert_eq!(w.refused_by(1, to_all.clone()), too_early(named, place));
            }
            w.names(place);
            w.do_by(1, to_all);
        }
    }
}

/// Dora (guest 1) was taken out of her own account with entry 20 of its log, and came back with entry 25. A
/// grant that names 19 says that its author did not know it.
#[test]
fn a_guest_who_was_out_of_his_own_account_gets_nothing_from_a_later_grant() {
    for mut w in both() {
        let mut log = FakeLog::first();
        if w.restore != RestoreEpoch::ZERO {
            // The servers of her account were set back as well.
            log.newest = seq(40);
            log.is_restored_to(15);
        }
        log.newest = seq(25);
        w.account.guests = Read::Known(log.clone());
        w.account.guests_out.push(TakenOut {
            at: seq(20),
            had: vec![x(1)],
        });
        let grant = |log: &FakeLog, place: u64, role: GrantRole| SpaceOp::Grant {
            to: GrantTo::Guest {
                account: account(2),
                member: ext_member(1),
                first_entry: log.hash_at(seq(0)),
                log: log.place(place),
            },
            role,
            cap_bytes: None,
            payer: Payer::Owner,
        };
        // While she is out she gets nothing, whatever the grant names.
        for place in [19, 25] {
            assert_eq!(
                w.refused_by(1, grant(&log, place, GrantRole::Editor)),
                SpaceRefusal::GuestNotAMember
            );
        }
        w.account.guests_back.insert(x(1));
        assert_eq!(
            w.refused_by(1, grant(&log, 19, GrantRole::Editor)),
            too_early(log.place(19), 20)
        );
        w.do_by(1, grant(&log, 20, GrantRole::Editor));
        // Less than she has is taken with an old place, and with an invented one it is not.
        w.do_by(1, grant(&log, 19, GrantRole::Viewer));
        assert_eq!(
            w.refused_by(1, grant(&log, 26, GrantRole::Viewer)),
            SpaceRefusal::GuestLogNotRead {
                account: account(2)
            }
        );
        let mut another = grant(&log, 25, GrantRole::Viewer);
        if let SpaceOp::Grant {
            to: GrantTo::Guest { log, .. },
            ..
        } = &mut another
        {
            log.hash = hash_of_fill(0x5A);
        }
        assert!(matches!(
            w.refused_by(1, another),
            SpaceRefusal::AnotherTeamLog { .. }
        ));
    }
}

/// What gives nobody a right is taken with an old place, whoever was taken out since.
#[test]
fn an_order_about_the_space_names_an_old_place() {
    let mut w = created();
    w.do_by(1, grant_op(m(7), SpaceRole::Editor));
    w.account.leaves(7, 61);
    w.names(60);
    for order in [
        history_op(HistoryMode::Forward),
        SpaceOp::Keep(Keep::NewObjects {
            rule: LockRule::None,
        }),
        SpaceOp::RequestEnd {
            request: request(1),
        },
    ] {
        match w.admit_by(1, order) {
            Ok(_) | Err(SpaceRefusal::NotYet { .. } | SpaceRefusal::NoSuchRequest) => {}
            Err(why) => panic!("{why}"),
        }
    }
    assert!(matches!(
        w.refused_by(1, rekey_after(2, 2, UpTo::Nothing)),
        SpaceRefusal::TakenOutAfterThePlace { .. }
    ));
}
