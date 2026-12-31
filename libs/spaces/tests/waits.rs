//! Orders that wait (planning/architecture.md section 7.5 "Notice and hold"): which ones ask for a person, who
//! may stop one, what is asked again at the end of a wait, and that everybody comes to the same state.

mod common;

use std::collections::BTreeMap;

use azlin_known::Read;
use azlin_policy::ExternalSharing;
use azlin_seams::{AccountKind, AccountRole, MemberKind, RestoreEpoch, Stamp};
use azlin_spaces::{
    apply_stored, settle, settle_stored, settle_to_head, takes, Authority, GrantRole, GrantTo,
    Grantee, HistoryDays, HistoryMode, Judged, Keep, LockDays, LockRule, Payer, PersonSays, Place,
    ReplayRefusal, SpaceDelta, SpaceEffects, SpaceEntry, SpaceKind, SpaceOp, SpaceOpName,
    SpaceRefusal, SpaceRole, SpaceState, StampsBy, Takes, WaitEnd, WrapNeed, MOST_WAITING,
};
use common::*;

const HOUR: u64 = 3_600;
const DAY: u64 = 24 * HOUR;

/// A space with the managers Anna (1), the owner of the account, and Eve (5). Whoever signs from now on does
/// it without a passkey, as a program on the computer would.
fn without_a_finger() -> World {
    let mut w = World::created(AccountKind::Team, SpaceKind::Shared, HistoryMode::Full);
    w.do_by(1, grant_op(m(5), SpaceRole::Manager));
    w.account
        .add_person(20, AccountRole::Member, MemberKind::App);
    w.account.person = PersonSays::No;
    w
}

fn days(n: u16) -> HistoryDays {
    HistoryDays::new(n).expect("a number of days")
}

fn keeps(n: u16) -> SpaceOp {
    SpaceOp::Keep(Keep::History { days: days(n) })
}

fn locks(rule: LockRule) -> SpaceOp {
    SpaceOp::Keep(Keep::NewObjects { rule })
}

fn lock_days(n: u16) -> LockDays {
    LockDays::new(n).expect("a number of days")
}

/// The app 20 may delete without the limits for people.
fn clearing_app() -> SpaceOp {
    SpaceOp::Grant {
        to: GrantTo::ClearingApp(member(20)),
        role: GrantRole::Editor,
        cap_bytes: None,
        payer: Payer::Owner,
    }
}

/// The place of the newest entry of the member list, as a `stop` names it.
fn newest(w: &World) -> Place {
    let head = w.state.chain_head().expect("the space is created");
    Place {
        seq: head.seq,
        hash: head.hash,
        restores: RestoreEpoch::ZERO,
    }
}

/// The member `n` signs an order that has to wait, at this time.
fn asks(w: &mut World, n: u8, op: SpaceOp, time: u64) -> Place {
    w.clock = time - 10;
    let effects = w.do_by(n, op);
    let place = newest(w);
    assert!(
        matches!(&effects.rows[..], [SpaceDelta::Space(_), SpaceDelta::Waiting(row)] if row.place == place),
        "{effects:?}"
    );
    place
}

fn settles(w: &mut World, time: u64) -> SpaceEffects {
    settle(&mut w.state, &w.account, at(time)).expect("the log of the team is at hand")
}

/// What the effects say about the ends of waits.
fn ends(effects: &SpaceEffects) -> Vec<(Place, WaitEnd)> {
    let over = effects.rows.iter().filter_map(|row| match row {
        SpaceDelta::WaitingOver { place, how } => Some((*place, *how)),
        SpaceDelta::Space(_)
        | SpaceDelta::Grant(_)
        | SpaceDelta::Request(_)
        | SpaceDelta::LogEnd(_)
        | SpaceDelta::Waiting(_) => None,
    });
    over.collect()
}

fn role(w: &World, grantee: Grantee) -> Option<SpaceRole> {
    let grant = w.state.grant(&grantee).filter(|grant| grant.is_active());
    grant.map(|grant| grant.role.word())
}

/// How many seconds an order of the member 1 waits.
fn waits_for(w: &World, op: SpaceOp) -> Result<u64, SpaceRefusal> {
    let admitted = w.admit_by(1, op)?;
    let judged = admitted.judged();
    assert_eq!((judged.wait, judged.by.member), (None, member(1)));
    Ok(judged.counts_from.as_secs() - admitted.stamp().as_secs())
}

#[test]
fn only_what_gives_a_lot_or_cannot_be_taken_back_asks_for_a_person() {
    let mut w = World::created(AccountKind::Team, SpaceKind::Shared, HistoryMode::Full);
    w.account
        .add_person(20, AccountRole::Member, MemberKind::App);
    w.do_by(1, grant_op(m(5), SpaceRole::Manager));
    w.do_by(1, grant_op(x(1), SpaceRole::Editor));
    w.do_by(1, grant_op(cap(2), SpaceRole::Editor));
    w.do_by(1, keeps(30));
    w.do_by(
        1,
        locks(LockRule::Governance {
            days: lock_days(30),
        }),
    );

    let give_a_lot = [
        grant_op(m(7), SpaceRole::Manager),
        grant_op(g(1), SpaceRole::Manager),
        grant_op(x(1), SpaceRole::Manager),
        grant_op(x(2), SpaceRole::Viewer),
        grant_op(cap(1), SpaceRole::Viewer),
        clearing_app(),
    ];
    let final_ones = [
        keeps(29),
        locks(LockRule::Governance {
            days: lock_days(29),
        }),
        locks(LockRule::None),
        locks(LockRule::Compliance { days: lock_days(1) }),
    ];
    let all_others = [
        grant_op(m(7), SpaceRole::Editor),
        grant_op(g(1), SpaceRole::Editor),
        // These take something away, or change nothing.
        grant_op(m(5), SpaceRole::Editor),
        grant_op(m(5), SpaceRole::Manager),
        grant_op(x(1), SpaceRole::Viewer),
        grant_op(cap(2), SpaceRole::Viewer),
        revoke_op(m(5)),
        revoke_op(x(1)),
        rekey_op(2, 2),
        history_op(HistoryMode::Forward),
        keeps(30),
        keeps(31),
        locks(LockRule::Governance {
            days: lock_days(31),
        }),
    ];
    let is_refused = |op: &SpaceOp| Err(SpaceRefusal::NeedsAPasskey { op: op.name() });

    for op in give_a_lot {
        w.account.person = PersonSays::Yes;
        assert_eq!(waits_for(&w, op.clone()), Ok(0), "{op:?}");
        for person in [PersonSays::No, PersonSays::HasNone] {
            w.account.person = person;
            assert_eq!(waits_for(&w, op.clone()), Ok(DAY), "{op:?}");
        }
        w.account.person = PersonSays::NotKnown;
        let refused = Err(SpaceRefusal::PasskeysNotKnown);
        assert_eq!(waits_for(&w, op.clone()), refused, "{op:?}");
    }
    for op in final_ones {
        w.account.person = PersonSays::Yes;
        assert_eq!(waits_for(&w, op.clone()), Ok(2 * DAY), "{op:?}");
        for person in [PersonSays::No, PersonSays::HasNone] {
            w.account.person = person;
            assert_eq!(waits_for(&w, op.clone()), is_refused(&op), "{op:?}");
        }
        w.account.person = PersonSays::NotKnown;
        let refused = Err(SpaceRefusal::PasskeysNotKnown);
        assert_eq!(waits_for(&w, op.clone()), refused, "{op:?}");
    }
    for op in all_others {
        for person in [PersonSays::No, PersonSays::HasNone, PersonSays::NotKnown] {
            w.account.person = person;
            assert_eq!(waits_for(&w, op.clone()), Ok(0), "{op:?}");
        }
    }

    // The devices write the times of this list themselves, so a wait would protect nobody.
    w.account.stamps_by = StampsBy::Signer;
    w.account.person = PersonSays::HasNone;
    assert_eq!(waits_for(&w, grant_op(m(7), SpaceRole::Manager)), Ok(0));
}

/// Before Anna signs, her screen says what the order needs and from when it counts. Afterwards it is so.
#[test]
fn what_an_order_takes_is_said_before_anybody_signs() {
    let mut w = without_a_finger();
    w.do_by(1, keeps(30));
    let now = w.now();
    let after = |wait: u64| at(now.as_secs() + wait);
    let orders = [
        (
            grant_op(m(7), SpaceRole::Manager),
            Takes::PasskeyOrWait { until: after(DAY) },
        ),
        (
            keeps(29),
            Takes::PasskeyAndWait {
                until: after(2 * DAY),
            },
        ),
        (grant_op(m(7), SpaceRole::Editor), Takes::AtOnce),
        (keeps(31), Takes::AtOnce),
        (rekey_op(2, 2), Takes::AtOnce),
    ];
    for (op, said) in orders {
        assert_eq!(takes(&w.state, &w.account, &op, now), Ok(said), "{op:?}");
        let counts_from = |w: &World| -> Result<Stamp, SpaceRefusal> {
            Ok(w.admit_by(1, op.clone())?.judged().counts_from)
        };
        w.account.person = PersonSays::Yes;
        let with_a_passkey = counts_from(&w);
        w.account.person = PersonSays::No;
        let without_one = counts_from(&w);
        let needs_one = SpaceRefusal::NeedsAPasskey { op: op.name() };
        let expected = match said {
            Takes::AtOnce => (Ok(now), Ok(now)),
            Takes::PasskeyOrWait { until } => (Ok(now), Ok(until)),
            Takes::PasskeyAndWait { until } => (Ok(until), Err(needs_one)),
        };
        assert_eq!((with_a_passkey, without_one), expected, "{op:?}");
    }
}

/// A program on Anna's laptop has no finger of hers. It invents a passkey, puts it beside an order that makes Mallory
/// a manager, and hopes that a guest, who cannot check it, counts the order at once.
#[test]
fn an_order_with_a_wrong_passkey_is_refused_and_does_not_wait() {
    let mut w = World::created(AccountKind::Team, SpaceKind::Shared, HistoryMode::Full);
    let op = grant_op(m(7), SpaceRole::Manager);
    let mut entry = w.build(device(1), op.clone(), &[]);
    entry.passkeys = vec![passkey_proof()];
    for person in [PersonSays::No, PersonSays::HasNone] {
        w.account.person = person;
        let refused = SpaceRefusal::NeedsAPasskey { op: op.name() };
        assert_eq!(refusal_of(w.admit_entry(&entry)), refused, "{person:?}");
        // Without the passkey the same order comes in, and everybody has a day to stop it.
        assert_eq!(waits_for(&w, op.clone()), Ok(DAY), "{person:?}");
    }
    w.account.person = PersonSays::Yes;
    w.admit_entry(&entry).expect("her own passkey");
}

/// Greta alone managed "Plans" of a business, and she has left. Anna (1) and Eve (2) name Bob (8). Somebody has broken into
/// Eve's laptop, and a program there signs beside Anna, who has touched her key. Only one person has looked at the order.
#[test]
fn an_order_of_two_administrators_needs_the_passkeys_of_both() {
    let mut w = World::new(AccountKind::Business);
    w.do_by(1, create_op(SpaceKind::Shared, HistoryMode::Full, 7, 1));
    w.account.suspend(7);
    let op = grant_op(m(8), SpaceRole::Manager);
    let without = w.build(device(1), op.clone(), &[device(2)]);
    let mut entry = without.clone();
    entry.passkeys = vec![passkey_proof()];
    let now = w.now();
    let in_a_day = Stamp::from_secs(now.as_secs() + DAY);
    let from = |w: &World, entry: &SpaceEntry| -> Result<Stamp, SpaceRefusal> {
        Ok(w.admit_entry(entry)?.judged().counts_from)
    };
    assert_eq!(from(&w, &entry), Ok(now), "both have touched their keys");

    let too_few = SpaceRefusal::NeedsAPasskey { op: op.name() };
    for (who, says) in [
        (1, PersonSays::No),
        (2, PersonSays::No),
        (2, PersonSays::HasNone),
    ] {
        w.account.says = BTreeMap::from([(member(who), says)]);
        assert_eq!(from(&w, &entry), Err(too_few.clone()), "{who} {says:?}");
        // Without the one passkey the order comes in, and Eve has a day to stop it.
        assert_eq!(from(&w, &without), Ok(in_a_day), "{who} {says:?}");
    }
    w.account.says = BTreeMap::from([(member(2), PersonSays::NotKnown)]);
    assert_eq!(from(&w, &entry), Err(SpaceRefusal::PasskeysNotKnown));

    // Eve leaves, and Anna is the only one who could sign. Then her own passkey is enough.
    w.account.person = PersonSays::No;
    w.account.says = BTreeMap::from([(member(1), PersonSays::Yes)]);
    w.account.suspend(2);
    let mut alone = w.build(device(1), op, &[]);
    alone.passkeys = vec![passkey_proof()];
    assert_eq!(from(&w, &alone), Ok(now));
}

/// As long as a space says nothing about its old versions the account does, and that is what counts as before.
#[test]
fn a_first_number_of_days_is_compared_with_the_one_of_the_account() {
    let mut w = without_a_finger();
    w.account.history = Read::Known(days(90));
    assert_eq!(waits_for(&w, keeps(90)), Ok(0));
    let refused = SpaceRefusal::NeedsAPasskey {
        op: SpaceOpName::Keep,
    };
    assert_eq!(waits_for(&w, keeps(89)), Err(refused.clone()));
    w.account.history = Read::NotThere;
    assert_eq!(waits_for(&w, keeps(3_650)), Err(refused));
}

#[test]
fn a_manager_made_without_a_finger_waits_for_a_day() {
    let mut w = without_a_finger();
    let place = asks(&mut w, 5, grant_op(m(7), SpaceRole::Manager), 5_000);
    let row = *w.state.waiting().next().expect("it waits");
    assert_eq!(
        (row.asked_at, row.counts_from, row.by.member),
        (at(5_000), at(5_000 + DAY), member(5))
    );
    let not_a_manager = SpaceRefusal::NotAManager {
        op: SpaceOpName::Rekey,
    };
    assert_eq!(role(&w, m(7)), None);
    assert_eq!(w.refused_by(7, rekey_op(2, 2)), not_a_manager);

    let before = w.state.state_hash();
    assert_eq!(settles(&mut w, 5_000 + DAY - 1).rows, []);
    assert_eq!(w.state.state_hash(), before);

    let effects = settles(&mut w, 5_000 + DAY);
    assert_eq!(ends(&effects), [(place, WaitEnd::Counts)]);
    assert_eq!(role(&w, m(7)), Some(SpaceRole::Manager));
    let grant = w.state.grant(&m(7)).expect("it counts");
    assert_eq!(grant.added_at, at(5_000 + DAY));
    // The computer that asked for it is long switched off. Another one brings the key.
    assert_eq!(effects.wraps, []);
    let need = WrapNeed {
        to: m(7),
        epoch: epoch(1),
    };
    assert_eq!(effects.later.wraps, [need]);
    w.clock = 5_000 + DAY;
    w.do_by(7, rekey_op(2, 2));
    assert_eq!(w.state.waiting().count(), 0);
}

/// Nobody has to look at noon exactly. The next entry ends the wait as well, and the state is the same.
#[test]
fn the_next_entry_ends_a_wait_too() {
    let run = |looks_at: &[u64], next: u64| {
        let mut w = without_a_finger();
        asks(&mut w, 1, grant_op(m(7), SpaceRole::Manager), 5_000);
        asks(&mut w, 1, grant_op(g(1), SpaceRole::Manager), 5_100);
        let mut wraps = Vec::new();
        for time in looks_at {
            wraps.extend(settles(&mut w, *time).later.wraps);
        }
        w.clock = next - 10;
        let effects = w.do_by(1, grant_op(m(8), SpaceRole::Viewer));
        let own = WrapNeed {
            to: m(8),
            epoch: epoch(1),
        };
        // Whoever signs this entry brings the key of Carol (8), and not those of the others.
        assert_eq!(effects.wraps, [own]);
        wraps.extend(effects.later.wraps);
        (w.state.state_hash(), wraps)
    };
    let late = 6_000 + DAY;
    let at_once = run(&[], late);
    assert_eq!(at_once.1.len(), 2);
    for looks_at in [
        vec![5_000 + DAY],
        vec![5_000 + DAY, 5_050 + DAY, 5_100 + DAY],
        vec![5_999 + DAY],
        vec![6_000 + DAY],
    ] {
        assert_eq!(run(&looks_at, late), at_once, "{looks_at:?}");
    }
    // An entry of the very second counts after it.
    assert_eq!(run(&[], 5_000 + DAY).1.len(), 1);
    assert_eq!(run(&[], 4_999 + DAY).1.len(), 0);
}

#[test]
fn who_may_stop_an_order_that_waits() {
    let mut w = without_a_finger();
    // Eve (5) is no manager any more after she signed it, so of the managers only Anna (1) is left.
    let place = asks(&mut w, 5, grant_op(m(7), SpaceRole::Manager), 5_000);
    w.do_by(1, grant_op(m(5), SpaceRole::Viewer));
    w.account.add_device(35, 5);
    w.account.person = PersonSays::Yes;
    w.do_by(1, grant_op(x(1), SpaceRole::Editor));
    w.do_by(1, grant_op(x(2), SpaceRole::Manager));
    w.do_by(1, grant_op(m(20), SpaceRole::Manager));
    let stop = |entry| SpaceOp::Stop { entry };

    for (device_id, may) in [
        (device(1), Ok(Authority::Manager)),
        (ext_device(2), Ok(Authority::Manager)),
        // Her other device.
        (device(35), Ok(Authority::OwnOrder)),
        (device(5), Ok(Authority::OwnOrder)),
        // An administrator who has no role in the space.
        (device(2), Ok(Authority::AdminRevoke)),
        (device(3), Err(SpaceRefusal::MayNotStop)),
        (device(7), Err(SpaceRefusal::MayNotStop)),
        // He is the owner of his own account, and an editor here.
        (ext_device(1), Err(SpaceRefusal::MayNotStop)),
        (
            device(20),
            Err(SpaceRefusal::AppMayOnlyRekey {
                op: SpaceOpName::Stop,
            }),
        ),
    ] {
        let admitted = w.try_admit_as(device_id, stop(place), &[]);
        let authority = admitted.map(|admitted| admitted.authority());
        assert_eq!(authority, may, "{device_id:?}");
    }

    // Another entry than the one that waits, and one that never waited.
    let another = Place {
        hash: hash_of_fill(9),
        ..place
    };
    let newest = newest(&w);
    for entry in [another, newest] {
        assert_eq!(w.refused_by(1, stop(entry)), SpaceRefusal::DoesNotWait);
    }

    let effects = w.do_by(2, stop(place));
    assert_eq!(ends(&effects), [(place, WaitEnd::Stopped)]);
    assert_eq!(w.refused_by(1, stop(place)), SpaceRefusal::DoesNotWait);
    assert_eq!(settles(&mut w, 5_000 + 9 * DAY).rows, []);
    assert_eq!(role(&w, m(7)), None);
}

/// When its time has come an order counts, and it is too late to stop it.
#[test]
fn nobody_stops_an_order_after_its_time() {
    let mut w = without_a_finger();
    let place = asks(&mut w, 5, grant_op(m(7), SpaceRole::Manager), 5_000);
    w.clock = 5_000 + DAY - 10;
    let stop = SpaceOp::Stop { entry: place };
    assert_eq!(w.refused_by(1, stop.clone()), SpaceRefusal::DoesNotWait);
    w.clock -= 1;
    w.do_by(1, stop);
}

#[test]
fn the_rules_are_asked_again_at_the_end_of_a_wait() {
    type Then = fn(&mut World);
    let manager = grant_op(m(7), SpaceRole::Manager);
    let group_as_manager = grant_op(g(1), SpaceRole::Manager);
    let guest = grant_op(x(1), SpaceRole::Editor);
    let secret = grant_op(cap(1), SpaceRole::Viewer);
    let cases: [(&str, &SpaceOp, Then, WaitEnd); 15] = [
        ("all is as before", &manager, |_| {}, WaitEnd::Counts),
        (
            "the computer was taken out",
            &manager,
            |w| w.account.deactivate_device(5),
            WaitEnd::NotAllowedAnyMore,
        ),
        (
            "the member who signed it was suspended",
            &manager,
            |w| w.account.suspend(5),
            WaitEnd::NotAllowedAnyMore,
        ),
        (
            "she manages the space no more",
            &manager,
            |w| {
                w.do_by(1, grant_op(m(5), SpaceRole::Editor));
            },
            WaitEnd::NotAllowedAnyMore,
        ),
        (
            "she got the role back in time",
            &manager,
            |w| {
                w.do_by(1, revoke_op(m(5)));
                w.account.person = PersonSays::Yes;
                w.do_by(1, grant_op(m(5), SpaceRole::Manager));
            },
            WaitEnd::Counts,
        ),
        (
            "the new manager left the team",
            &manager,
            |w| w.account.leaves(7, 3),
            WaitEnd::NotAllowedAnyMore,
        ),
        (
            "he left the team after the wait",
            &manager,
            |w| {
                w.account.leaves(7, 3);
                w.account.is_from(3, at(5_000 + DAY));
            },
            WaitEnd::Counts,
        ),
        (
            "he left it a second before",
            &manager,
            |w| {
                w.account.leaves(7, 3);
                w.account.is_from(3, at(4_999 + DAY));
            },
            WaitEnd::NotAllowedAnyMore,
        ),
        (
            "somebody left the group",
            &group_as_manager,
            |w| w.account.took_out(3, vec![g(1)]),
            WaitEnd::NotAllowedAnyMore,
        ),
        (
            "somebody left another group",
            &group_as_manager,
            |w| w.account.took_out(3, vec![m(8), g(2)]),
            WaitEnd::Counts,
        ),
        ("a guest", &guest, |_| {}, WaitEnd::Counts),
        (
            "the policy lets no guests in any more",
            &guest,
            |w| w.account.policy.external_sharing = ExternalSharing::SameWorkspaceOnly,
            WaitEnd::NotAllowedAnyMore,
        ),
        ("whoever has the secret", &secret, |_| {}, WaitEnd::Counts),
        (
            "the policy shares with nobody outside any more",
            &secret,
            |w| w.account.policy.external_sharing = ExternalSharing::SameWorkspaceOnly,
            WaitEnd::NotAllowedAnyMore,
        ),
        // Not everybody who reads the list has the log of his account, so it says nothing about the list.
        // Whoever checks his entries looks him up (`Writers`).
        (
            "the guest left his account",
            &guest,
            |w| w.account.guest_leaves(1, 2),
            WaitEnd::Counts,
        ),
    ];
    for (what, op, then, how) in cases {
        let mut w = without_a_finger();
        w.account.log.newest = seq(2);
        let place = asks(&mut w, 5, op.clone(), 5_000);
        then(&mut w);
        let before = w.state.clone();
        let effects = settles(&mut w, 5_000 + DAY);
        assert_eq!(ends(&effects), [(place, how)], "{what}");
        let SpaceOp::Grant { to, .. } = op else {
            panic!("{what}: a grant");
        };
        let counts = role(&w, to.grantee()).is_some();
        assert_eq!(counts, how == WaitEnd::Counts, "{what}");

        // The next entry comes to the same end.
        let next = |w: &mut World| {
            w.clock = 6_000 + DAY;
            w.do_by(1, history_op(HistoryMode::Forward));
            w.state.state_hash()
        };
        let after_settling = next(&mut w);
        w.state = before;
        assert_eq!(next(&mut w), after_settling, "{what}");
    }
}

/// Carol of another account (guest 1) manages the space and pays for at most 100 bytes. She asks to be an editor
/// without that bound. Before her wait is over the other managers leave.
#[test]
fn a_wait_does_not_take_the_last_manager() {
    let mut w = World::created(AccountKind::Team, SpaceKind::Shared, HistoryMode::Full);
    let with_a_bound = grant_full(x(1), SpaceRole::Manager, Some(100), Payer::Grantee);
    w.do_by(1, with_a_bound);
    w.account.person = PersonSays::No;
    w.clock = 5_000;
    w.do_by_ext(1, grant_op(x(1), SpaceRole::Editor));
    let place = newest(&w);
    assert_eq!(w.state.waiting().count(), 1);
    let mut without_anna = w.state.clone();
    w.do_by(1, revoke_op(m(1)));
    std::mem::swap(&mut without_anna, &mut w.state);

    let effects = settles(&mut w, 6_000 + DAY);
    assert_eq!(ends(&effects), [(place, WaitEnd::Counts)]);
    w.state = without_anna;
    let effects = settles(&mut w, 6_000 + DAY);
    assert_eq!(ends(&effects), [(place, WaitEnd::NotAllowedAnyMore)]);
    assert_eq!(role(&w, x(1)), Some(SpaceRole::Manager));
}

/// An administrator gives a new manager to a space that has none left. In the meantime it got one.
#[test]
fn the_right_of_an_administrator_ends_with_the_next_manager() {
    let orphaned = || {
        let mut w = World::new(AccountKind::Team);
        w.do_by(1, create_op(SpaceKind::Shared, HistoryMode::Full, 7, 1));
        w.account.suspend(7);
        w.account.person = PersonSays::No;
        w
    };
    let mut w = orphaned();
    let place = asks(&mut w, 2, grant_op(m(8), SpaceRole::Manager), 5_000);
    let effects = settles(&mut w, 5_000 + DAY);
    assert_eq!(ends(&effects), [(place, WaitEnd::Counts)]);

    let mut w = orphaned();
    let place = asks(&mut w, 2, grant_op(m(8), SpaceRole::Manager), 5_000);
    w.account.person = PersonSays::Yes;
    w.do_by(1, grant_op(m(9), SpaceRole::Manager));
    let effects = settles(&mut w, 5_000 + DAY);
    assert_eq!(ends(&effects), [(place, WaitEnd::NotAllowedAnyMore)]);
    assert_eq!(role(&w, m(8)), None);
}

#[test]
fn a_newer_order_about_the_same_thing_ends_an_older_one() {
    // Bob (7) shall be a manager, and then Anna makes him a viewer.
    let mut w = without_a_finger();
    let place = asks(&mut w, 5, grant_op(m(7), SpaceRole::Manager), 5_000);
    let effects = w.do_by(1, grant_op(m(8), SpaceRole::Viewer));
    assert_eq!(ends(&effects), [], "that is somebody else");
    let effects = w.do_by(1, grant_op(m(7), SpaceRole::Viewer));
    assert_eq!(ends(&effects), [(place, WaitEnd::Overtaken)]);
    settles(&mut w, 5_000 + DAY);
    assert_eq!(role(&w, m(7)), Some(SpaceRole::Viewer));

    // Two orders wait, and the later one is about the same person. When it counts the older one did already.
    let mut w = without_a_finger();
    let first = asks(&mut w, 5, grant_op(x(1), SpaceRole::Editor), 5_000);
    let second = asks(&mut w, 1, grant_op(x(1), SpaceRole::Viewer), 6_000);
    let effects = settles(&mut w, 9_000 + DAY);
    let both = [(first, WaitEnd::Counts), (second, WaitEnd::Counts)];
    assert_eq!(ends(&effects), both);
    assert_eq!(role(&w, x(1)), Some(SpaceRole::Viewer));

    // Fewer days for the old versions wait. More days end that, and the lock of new objects has no part in it.
    let mut w = without_a_finger();
    w.do_by(1, keeps(60));
    w.account.person = PersonSays::Yes;
    let shorter = asks(&mut w, 1, keeps(30), 5_000);
    let compliance = LockRule::Compliance { days: lock_days(9) };
    let lock = asks(&mut w, 1, locks(compliance), 6_000);
    let effects = w.do_by(5, keeps(90));
    assert_eq!(ends(&effects), [(shorter, WaitEnd::Overtaken)]);
    let effects = settles(&mut w, 9_000 + 2 * DAY);
    assert_eq!(ends(&effects), [(lock, WaitEnd::Counts)]);
    let row = w.state.row().expect("the space is created");
    assert_eq!(
        (row.history_days, row.new_objects),
        (Some(days(90)), compliance)
    );
}

#[test]
fn in_an_archived_space_the_time_stands_still() {
    let mut w = without_a_finger();
    asks(&mut w, 5, grant_op(m(7), SpaceRole::Manager), 5_000);
    let mut in_time = w.state.clone();
    w.state.archive(at(5_000 + DAY - 1));
    assert_eq!(settles(&mut w, 5_000 + 9 * DAY).rows, []);
    assert_eq!(w.state.waiting().count(), 1);
    in_time.archive(at(5_000 + DAY));
    w.state = in_time;
    settles(&mut w, 5_000 + 9 * DAY);
    assert_eq!(role(&w, m(7)), Some(SpaceRole::Manager));
}

#[test]
fn a_team_log_that_cannot_be_read_ends_no_wait() {
    let mut w = without_a_finger();
    asks(&mut w, 5, grant_op(m(7), SpaceRole::Manager), 5_000);
    let before = w.state.state_hash();
    w.account.log_is_damaged = true;
    let now = at(5_000 + DAY);
    let refused = settle(&mut w.state, &w.account, now).expect_err("nobody knows it");
    assert_eq!(refused, SpaceRefusal::TeamLogUnreadable);
    assert_eq!(w.state.state_hash(), before);
    let another = FakeAccount {
        id: account(3),
        ..w.account.clone()
    };
    let refused = settle(&mut w.state, &another, now).expect_err("another account");
    assert_eq!(refused, SpaceRefusal::WrongAccount);
}

/// One entry with all that a node keeps of it.
struct Row {
    entry: SpaceEntry,
    judged: Judged,
    at: u64,
}

/// A list with every way a wait can end, one row for each entry, and one that still waits.
fn kept_rows() -> (World, Vec<Row>) {
    let mut w = World::new(AccountKind::Team);
    let mut rows: Vec<Row> = Vec::new();
    let mut takes = |w: &mut World, n: u8, op: SpaceOp| {
        let entry = w.build(device(n), op, &[]);
        let admitted = w.admit_entry(&entry).expect("it is right");
        let judged = admitted.judged();
        let stamp = admitted.stamp().as_secs();
        let effects = azlin_spaces::apply(&mut w.state, admitted);
        assert!(effects.applied);
        w.clock += 10;
        rows.push(Row {
            entry,
            judged,
            at: stamp,
        });
        for (place, how) in ends(&effects) {
            rows[place.seq.get() as usize].judged.wait = Some(how);
        }
        newest(w)
    };
    takes(
        &mut w,
        1,
        create_op(SpaceKind::Shared, HistoryMode::Full, 1, 1),
    );
    takes(&mut w, 1, grant_op(m(5), SpaceRole::Manager));
    w.account.person = PersonSays::No;
    takes(&mut w, 1, grant_op(m(7), SpaceRole::Manager));
    let stopped = takes(&mut w, 5, grant_op(m(8), SpaceRole::Manager));
    takes(&mut w, 5, grant_op(x(1), SpaceRole::Editor));
    takes(&mut w, 5, SpaceOp::Stop { entry: stopped });
    takes(&mut w, 5, grant_op(g(2), SpaceRole::Manager));
    w.account.took_out(3, vec![g(2)]);
    w.account.person = PersonSays::Yes;
    takes(&mut w, 1, grant_op(x(1), SpaceRole::Viewer));
    w.clock += 2 * DAY;
    takes(&mut w, 7, rekey_op(2, 2));
    w.account.person = PersonSays::No;
    takes(&mut w, 1, grant_op(m(9), SpaceRole::Manager));
    (w, rows)
}

/// A node that starts again works out the state from its rows. It asks nobody what the team looked like then.
#[test]
fn the_kept_rows_give_the_same_state() {
    let (mut w, rows) = kept_rows();
    let all: Vec<Option<WaitEnd>> = rows.iter().map(|row| row.judged.wait).collect();
    let expected = [
        None,
        None,
        Some(WaitEnd::Counts),
        Some(WaitEnd::Stopped),
        Some(WaitEnd::Overtaken),
        None,
        Some(WaitEnd::NotAllowedAnyMore),
        None,
        None,
        None,
    ];
    assert_eq!(all, expected);
    let mut again = SpaceState::new(space(1), account(1));
    for row in &rows {
        let effects = apply_stored(&mut again, &row.entry, &row.judged, at(row.at));
        assert!(effects.expect("the rows fit").applied);
    }
    assert_eq!(again.state_hash(), w.state.state_hash());
    // The last one still waits, and both go on alike.
    let later = w.clock + 3 * DAY;
    settle(&mut again, &w.account, at(later)).expect("the log is at hand");
    let effects = settles(&mut w, later);
    assert_eq!(role(&w, m(9)), Some(SpaceRole::Manager));
    assert_eq!(again.state_hash(), w.state.state_hash());

    // The node had written down how this one ended, and starts again after that.
    let mut again = SpaceState::new(space(1), account(1));
    for row in &rows {
        let mut judged = row.judged;
        for (place, how) in ends(&effects) {
            if place.seq == row.entry.text.seq {
                judged.wait = Some(how);
            }
        }
        apply_stored(&mut again, &row.entry, &judged, at(row.at)).expect("the rows fit");
    }
    assert_eq!(again.waiting().count(), 1);
    let by_the_row = settle_stored(&mut again, at(later)).expect("the row says it");
    assert_eq!(by_the_row, effects);
    assert_eq!(again.state_hash(), w.state.state_hash());
}

#[test]
fn a_wait_without_a_kept_end_is_not_ended_from_the_rows() {
    let (w, _) = kept_rows();
    let mut state = w.state.clone();
    let now = at(w.clock + 3 * DAY);
    assert_eq!(
        settle_stored(&mut state, now),
        Err(ReplayRefusal::NotApplied { at: seq(9) })
    );
    assert_eq!(state.state_hash(), w.state.state_hash());
    let early = settle_stored(&mut state, at(w.clock)).expect("it still waits");
    assert_eq!(early.rows, []);
}

#[test]
fn rows_that_do_not_fit_are_refused_and_change_nothing() {
    let (_, rows) = kept_rows();
    // Nobody wrote down how the wait of entry 2 ended, and entry 8 comes a day later.
    let mut state = SpaceState::new(space(1), account(1));
    for (n, row) in rows.iter().enumerate() {
        let mut judged = row.judged;
        if n == 2 {
            judged.wait = None;
        }
        let before = state.state_hash();
        let result = apply_stored(&mut state, &row.entry, &judged, at(row.at));
        if n < 8 {
            assert!(result.is_ok(), "entry {n}");
        } else {
            assert_eq!(result, Err(ReplayRefusal::NotApplied { at: seq(8) }));
            assert_eq!(state.state_hash(), before);
            break;
        }
    }
    // A row is missing.
    let mut state = SpaceState::new(space(1), account(1));
    for row in [&rows[0], &rows[2]] {
        let result = apply_stored(&mut state, &row.entry, &row.judged, at(row.at));
        if row.entry.text.seq == seq(2) {
            assert!(matches!(
                result,
                Err(ReplayRefusal::Refused { at, .. }) if at == seq(2)
            ));
        }
    }
}

/// The words that a node writes into its rows.
#[test]
fn an_end_of_a_wait_has_one_word() {
    for how in WaitEnd::ALL {
        assert_eq!(how.as_str().parse::<WaitEnd>(), Ok(*how));
    }
    for word in ["Counts", " counts", "", "not_allowed"] {
        assert!(word.parse::<WaitEnd>().is_err(), "{word:?}");
    }
    assert_eq!("own_order".parse::<Authority>(), Ok(Authority::OwnOrder));
}

// ---------------------------------------------------------------------------------------------
// The first seven days of a manager
// ---------------------------------------------------------------------------------------------

/// Whether the member `n` may end the role of this manager, by taking the grant away and by a lesser role.
fn takes_out(w: &World, n: u8, grantee: Grantee) -> [Result<Authority, SpaceRefusal>; 2] {
    [revoke_op(grantee), grant_op(grantee, SpaceRole::Viewer)]
        .map(|op| w.admit_by(n, op).map(|admitted| admitted.authority()))
}

const YES: [Result<Authority, SpaceRefusal>; 2] = [Ok(Authority::Manager), Ok(Authority::Manager)];
const TOO_SHORTLY: [Result<Authority, SpaceRefusal>; 2] = [
    Err(SpaceRefusal::ManagesTooShortly),
    Err(SpaceRefusal::ManagesTooShortly),
];

/// A program on Anna's (1) computer made Mallory (7) a manager.
#[test]
fn a_new_manager_takes_the_role_from_nobody_before_him() {
    let mut w = World::created(AccountKind::Team, SpaceKind::Shared, HistoryMode::Full);
    w.clock = 9_990;
    w.do_by(1, grant_op(m(7), SpaceRole::Manager));
    w.do_by(1, grant_op(m(8), SpaceRole::Manager));
    w.do_by(1, grant_op(m(9), SpaceRole::Editor));
    assert_eq!(takes_out(&w, 7, m(1)), TOO_SHORTLY);
    // Whoever came after him, somebody who is no manager, and himself.
    assert_eq!(takes_out(&w, 7, m(8)), YES);
    assert_eq!(takes_out(&w, 7, m(9)), YES);
    assert_eq!(takes_out(&w, 7, m(7)), YES);
    assert_eq!(takes_out(&w, 1, m(7)), YES);
    // Another role in between does not make him older.
    w.do_by(1, grant_op(m(7), SpaceRole::Viewer));
    w.clock = 9_990 + 7 * DAY;
    w.do_by(1, grant_op(m(7), SpaceRole::Manager));
    assert_eq!(takes_out(&w, 7, m(1)), TOO_SHORTLY);
    // After seven days he may.
    w.clock = 9_990 + 14 * DAY - 1;
    assert_eq!(takes_out(&w, 7, m(1)), TOO_SHORTLY);
    w.clock += 1;
    assert_eq!(takes_out(&w, 7, m(1)), YES);
}

/// The seven days are about the role of a manager. An owner or administrator of the account takes a grant away
/// without that role, but he gives nobody a new one.
#[test]
fn an_administrator_needs_no_seven_days() {
    let mut w = World::created(AccountKind::Team, SpaceKind::Shared, HistoryMode::Full);
    w.do_by(1, grant_op(m(2), SpaceRole::Manager));
    assert_eq!(
        takes_out(&w, 2, m(1)),
        [
            Ok(Authority::AdminRevoke),
            Err(SpaceRefusal::ManagesTooShortly)
        ]
    );
}

/// Eve (9) comes into the group of the managers today.
#[test]
fn a_manager_through_a_group_counts_from_the_later_of_two_days() {
    let mut w = World::created(AccountKind::Team, SpaceKind::Shared, HistoryMode::Full);
    w.account.put_in_groups(9, &[1]);
    w.clock = 9_990;
    w.do_by(1, grant_op(g(1), SpaceRole::Manager));
    let mut since = |time: u64| {
        let key = (member(9), group(1));
        w.account.in_group_since.insert(key, at(time));
        w.clock = 9_990 + 8 * DAY;
        takes_out(&w, 9, m(1))
    };
    // The group has the role for eight days.
    assert_eq!(since(1), YES);
    assert_eq!(since(10_000 + DAY), YES);
    assert_eq!(since(10_001 + DAY), TOO_SHORTLY);
    w.account.in_group_since.clear();
    let not_known = [
        Err(SpaceRefusal::TeamLogUnreadable),
        Err(SpaceRefusal::TeamLogUnreadable),
    ];
    assert_eq!(takes_out(&w, 9, m(1)), not_known);
    // The group itself has the role for six days, and she is in it since ever.
    let key = (member(9), group(1));
    w.account.in_group_since.insert(key, at(1));
    w.clock = 9_990 + 6 * DAY;
    assert_eq!(takes_out(&w, 9, m(1)), TOO_SHORTLY);
    // Without a clock of ours nobody can say how long that is.
    w.account.stamps_by = StampsBy::Signer;
    assert_eq!(takes_out(&w, 9, m(1)), YES);
}

/// A program on Anna's computer lets in one stranger after the other.
#[test]
fn sixty_four_orders_of_one_person_wait_and_no_more() {
    let mut w = without_a_finger();
    let stranger = || grant_op(m(7), SpaceRole::Manager);
    let first = asks(&mut w, 1, stranger(), 10_000);
    for _ in 1..MOST_WAITING {
        w.do_by(1, stranger());
    }
    assert_eq!(MOST_WAITING, 64);
    assert_eq!(w.state.waiting().count(), MOST_WAITING);
    assert_eq!(w.refused_by(1, stranger()), SpaceRefusal::TooManyWait);
    // Another manager has a number of his own, and what does not wait goes on. So does an order with a passkey.
    w.do_by(5, stranger());
    w.do_by(1, grant_op(m(3), SpaceRole::Editor));
    w.account.person = PersonSays::Yes;
    w.do_by(1, grant_op(m(6), SpaceRole::Manager));
    // An order that is final waits with a passkey too.
    assert_eq!(w.refused_by(1, keeps(1)), SpaceRefusal::TooManyWait);
    // Each one that is stopped makes room for another.
    w.account.person = PersonSays::No;
    w.do_by(5, SpaceOp::Stop { entry: first });
    w.do_by(1, stranger());
    assert_eq!(w.refused_by(1, stranger()), SpaceRefusal::TooManyWait);
}

/// Mallory (7) waits for his role, and a server that works for him gives the next entry the time of tomorrow.
#[test]
fn an_entry_later_than_the_signed_head_is_an_alarm() {
    let mut w = without_a_finger();
    asks(&mut w, 1, grant_op(m(7), SpaceRole::Manager), 10_000);
    let honest = w.state.clone();
    w.clock = 10_000 + DAY - 10;
    w.do_by(5, grant_op(m(3), SpaceRole::Viewer));
    let entry = at(10_000 + DAY);
    // The head of the servers is from ten minutes after the order.
    let head = at(10_600);
    let read = settle_to_head(&mut w.state, &w.account, head);
    assert_eq!(refusal_of(read), SpaceRefusal::AfterHead { entry, head });
    // A head of the same second as the newest entry covers it.
    settle_to_head(&mut w.state, &w.account, entry).expect("the head is not older");
    assert_eq!(role(&w, m(7)), Some(SpaceRole::Manager));

    // Without that entry a head ends the wait when its own time has come, and not before.
    w.state = honest;
    let day = 10_000 + DAY;
    settle_to_head(&mut w.state, &w.account, at(day - 1)).expect("an honest head");
    assert_eq!(role(&w, m(7)), None);
    settle_to_head(&mut w.state, &w.account, at(day)).expect("an honest head");
    assert_eq!(role(&w, m(7)), Some(SpaceRole::Manager));
}
