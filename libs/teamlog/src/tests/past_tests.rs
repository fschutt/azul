//! Tests of the questions about an earlier place of the log: what the state says about a place is what it
//! said when that place was the newest one, and whoever lost something since is in the list of losses.
//!
//! Implements planning/architecture.md section 5.9 and section 5.6.

use std::collections::BTreeSet;

use azlin_policy::Policy;
use azlin_seams::sim::Rng;
use azlin_seams::{AccountKind, ChainSeq, MemberKind, RestoreEpoch, Span, Stamp};

use super::kit::{
    account, at, device, device_remove_op, group, hash, keys, member, names_key, secret_hash, Kit,
};
use crate::devices::DeviceState;
use crate::members::{AppSpec, MemberState};
use crate::ops::{GroupKind, GroupRole, GroupState, NameOf, Op};
use crate::past::{Loss, LostBy, MemberThen, NotReadSoFar};
use crate::roles::Role;
use crate::state::TeamState;

/// Members, devices and groups have the numbers 1 to 9.
const NUMBERS: std::ops::RangeInclusive<u8> = 1..=9;

fn place(n: u64) -> ChainSeq {
    ChainSeq::new(n)
}

/// The place of the newest entry.
fn newest(state: &TeamState) -> ChainSeq {
    state.head().expect("a genesis").seq
}

/// The losses after `after`, seen from the newest place.
fn losses(kit: &Kit, after: ChainSeq) -> Vec<Loss> {
    let then = kit.state.at_place(newest(&kit.state)).expect("it is read");
    then.taken_out_after(after).cloned().collect()
}

fn any_op(rng: &mut Rng, now: u64) -> Op {
    let mut upto = |n: u64| rng.below(n).unwrap_or(0);
    let mut number = || (upto(9) + 1) as u8;
    let (a, b, c) = (number(), number(), number());
    let some = upto(4);
    match upto(16) {
        0 => Op::GroupCreate {
            group: group(a),
            parent: (some > 0).then(|| group(b)),
        },
        1 => Op::GroupMove {
            group: group(a),
            new_parent: group(b),
        },
        2 => Op::GroupKind {
            group: group(9),
            kind: if some == 0 {
                GroupKind::Department
            } else {
                GroupKind::Everyone
            },
        },
        3 | 4 => Op::GroupMember {
            group: group(a),
            member: member(b),
            present: some > 0,
        },
        5 => Op::GroupRole {
            group: group(a),
            member: member(b),
            role: if upto(3) == 0 {
                GroupRole::Owner
            } else {
                GroupRole::Member
            },
            ends: (some > 0).then(|| at(now + upto(400))),
        },
        6 => Op::MemberRole {
            member: member(a),
            role: if some > 1 { Role::Member } else { Role::Guest },
            admin_scope: None,
        },
        7 if some == 0 => Op::MemberSuspend { member: member(a) },
        7 if some == 1 => Op::MemberRemove { member: member(a) },
        7 if some == 2 => Op::MemberResume { member: member(a) },
        8 | 9 => Op::DeviceAdd {
            member: member(a),
            device: device(b),
            keys: keys(c),
            note: None,
        },
        10 => device_remove_op(a),
        // Groups 7 and 8 are projects with a day.
        11 | 12 => Op::GroupKind {
            group: group(7 + a % 2),
            kind: if some == 0 {
                GroupKind::Team
            } else {
                GroupKind::Project
            },
        },
        13 | 14 => Op::GroupState {
            group: group(7 + a % 2),
            state: GroupState::Active,
            ends: (some > 0).then(|| at(now + upto(400))),
        },
        _ => Op::MemberInvite {
            member: member(a),
            kind: MemberKind::Person,
            role: Role::Member,
            invite_hash: secret_hash(a),
            groups: BTreeSet::new(),
            app: None,
        },
    }
}

/// A team in which much happens, and its state after each entry.
fn a_long_life(seed: u64) -> (Kit, Vec<(Stamp, TeamState)>) {
    let mut rng = Rng::new(seed);
    let mut kit = Kit::new(AccountKind::Business);
    let mut after = vec![(
        kit.state.tip().last_at().expect("a genesis"),
        kit.state.clone(),
    )];
    while after.len() < 120 {
        let now = kit.next_stamp();
        let op = any_op(&mut rng, now.as_secs());
        let invited = match &op {
            Op::MemberInvite { member, .. } => Some(member.as_bytes()[0]),
            _ => None,
        };
        if !kit.step(1, 1, op).applied {
            continue;
        }
        after.push((now, kit.state.clone()));
        if let Some(n) = invited {
            let now = kit.next_stamp();
            if kit.join(n).applied {
                after.push((now, kit.state.clone()));
            }
        }
    }
    (kit, after)
}

#[test]
fn an_earlier_place_says_what_the_state_said_then() {
    for seed in 0..20 {
        let (kit, after) = a_long_life(seed);
        for (index, (stamp, state)) in after.iter().enumerate() {
            let then = kit.state.at_place(newest(state)).expect("it is read");
            assert_eq!((then.place(), then.stamp()), (place(index as u64), *stamp));
            for n in NUMBERS {
                let member_then = state.member(&member(n)).map(|found| MemberThen {
                    state: found.state,
                    role: found.role,
                });
                assert_eq!(then.member(&member(n)), member_then);
                let device_then = state
                    .device(&device(n))
                    .map(|found| (found.member, &found.keys, found.state));
                assert_eq!(
                    then.device(&device(n))
                        .map(|found| (found.member, found.keys, found.state)),
                    device_then
                );
                assert_eq!(
                    then.has_group(&group(n)),
                    state.groups().contains(&group(n))
                );
                for later in [0, 150, 300, 5_000] {
                    let now = at(stamp.as_secs() + later);
                    assert_eq!(
                        then.groups_of(&member(n), now),
                        state.effective_groups(&member(n), now),
                        "seed {seed}, place {index}, member {n}, {later} seconds later"
                    );
                }
            }
        }
    }
}

/// A new key names an earlier place, and then the people of that place count. So everybody who had
/// something there and has it no longer must be in the list, whatever the entry was that took it. And
/// whoever reads the list finds this member with it.
#[test]
fn whoever_had_something_and_has_it_no_longer_is_in_the_list() {
    let mut lost = 0usize;
    for seed in 0..8 {
        let (_, after) = a_long_life(seed);
        for (index, (now, state)) in after.iter().enumerate() {
            let then = state.at_place(newest(state)).expect("it is read");
            for (_, earlier) in after.iter().take(index) {
                let since: Vec<&Loss> = then.taken_out_after(newest(earlier)).collect();
                for n in NUMBERS {
                    let active = |state: &TeamState| {
                        state
                            .member(&member(n))
                            .is_some_and(|found| found.state == MemberState::Active)
                    };
                    let works = |state: &TeamState| {
                        let device = state.device(&device(n))?;
                        (device.state != DeviceState::Revoked).then_some(device.member)
                    };
                    let mut must_be_there: Vec<_> = Vec::new();
                    if active(earlier) && !active(state) {
                        must_be_there.push(member(n));
                    }
                    if let (Some(owner), None) = (works(earlier), works(state)) {
                        let could_act = earlier
                            .member(&owner)
                            .is_some_and(|found| found.state == MemberState::Active);
                        must_be_there.extend(could_act.then_some(owner));
                    }
                    for who in must_be_there {
                        lost += 1;
                        assert!(since.iter().any(|loss| match loss.by {
                            LostBy::Member(member) | LostBy::Device { member, .. } => member == who,
                            LostBy::InGroups(_) | LostBy::Below(_) | LostBy::Ways(_) => false,
                        }));
                    }
                    let finds = |loss: &Loss| match loss.by {
                        LostBy::Member(who) | LostBy::InGroups(who) => who == member(n),
                        LostBy::Device { .. } | LostBy::Ways(_) => false,
                        LostBy::Below(top) => {
                            let (_, before) = &after[loss.at.get() as usize - 1];
                            before.effective_groups(&member(n), *now).contains(&top)
                        }
                    };
                    let had = earlier.effective_groups(&member(n), *now);
                    let has = state.effective_groups(&member(n), *now);
                    for gone in had.iter().filter(|group| !has.contains(group)) {
                        lost += 1;
                        assert!(
                            since
                                .iter()
                                .any(|loss| loss.groups.contains(gone) && finds(loss)),
                            "seed {seed}, places {} to {index}, member {n}",
                            newest(earlier)
                        );
                    }
                }
            }
        }
    }
    assert!(lost > 500, "only {lost} losses were looked at");
}

/// Groups 1 > 2 > 3, and 4 on the top. Member 5 is in 3, member 6 in 4.
fn three_floors() -> Kit {
    let mut kit = Kit::new(AccountKind::Business);
    assert!(kit.make_group(1, None).applied);
    assert!(kit.make_group(2, Some(1)).applied);
    assert!(kit.make_group(3, Some(2)).applied);
    assert!(kit.make_group(4, None).applied);
    kit.enrol(5, Role::Member, &[3]);
    kit.enrol(6, Role::Member, &[4]);
    kit
}

#[test]
fn a_loss_names_exactly_what_was_lost() {
    let mut kit = three_floors();
    let before = newest(&kit.state);
    assert!(losses(&kit, place(0)).is_empty());
    let steps = [
        // Out of one group, and in the two above it only through that one.
        (
            Op::GroupMember {
                group: group(3),
                member: member(5),
                present: false,
            },
            Some(LostBy::InGroups(member(5))),
            vec![1, 2, 3],
        ),
        // A new name takes nothing away. An end does, and a later end does not.
        (Op::GroupRename { group: group(4) }, None, vec![]),
        (
            Op::Rename {
                who: NameOf::Member { member: member(5) },
            },
            None,
            vec![],
        ),
        (
            Op::GroupRole {
                group: group(4),
                member: member(6),
                role: GroupRole::Member,
                ends: Some(at(1_000_000)),
            },
            Some(LostBy::InGroups(member(6))),
            vec![4],
        ),
        (
            Op::GroupRole {
                group: group(4),
                member: member(6),
                role: GroupRole::Member,
                ends: Some(at(2_000_000)),
            },
            None,
            vec![],
        ),
        // Whoever has the device had all that its owner has.
        (
            device_remove_op(6),
            Some(LostBy::Device {
                member: member(6),
                device: device(6),
            }),
            vec![4],
        ),
        (
            Op::GroupMove {
                group: group(3),
                new_parent: group(4),
            },
            Some(LostBy::Below(group(3))),
            vec![1, 2],
        ),
        (
            Op::MemberRemove { member: member(5) },
            Some(LostBy::Member(member(5))),
            vec![],
        ),
    ];
    let mut expected = Vec::new();
    for (op, by, groups) in steps {
        let name = op.name();
        let since = kit.next_stamp();
        assert!(kit.step(1, 1, op).applied, "{name}");
        if let Some(by) = by {
            expected.push(Loss {
                at: newest(&kit.state),
                by,
                groups: groups.into_iter().map(group).collect(),
                since,
            });
        }
        assert_eq!(losses(&kit, before), expected, "{name}");
    }
    // From an earlier place only the losses up to there are seen, and only those after the asked one.
    let then = kit.state.at_place(expected[2].at).expect("it is read");
    let seen: Vec<Loss> = then.taken_out_after(expected[0].at).cloned().collect();
    assert_eq!(seen, expected[1..=2]);
    // Every day on which a membership of his was to end, also the one that was put off.
    assert_eq!(
        kit.state.ends_of(&member(6)),
        BTreeSet::from([at(1_000_000), at(2_000_000)])
    );
}

/// Group 3 is a project in group 2. Member 5 is in it and member 6 owns it.
fn a_project() -> Kit {
    let mut kit = three_floors();
    let steps = [
        Op::GroupKind {
            group: group(3),
            kind: GroupKind::Project,
        },
        Op::GroupMember {
            group: group(3),
            member: member(6),
            present: true,
        },
        in_group_3(6, GroupRole::Owner),
    ];
    for op in steps {
        assert!(kit.step(1, 1, op).applied);
    }
    kit
}

fn in_group_3(n: u8, role: GroupRole) -> Op {
    Op::GroupRole {
        group: group(3),
        member: member(n),
        role,
        ends: None,
    }
}

/// From this second on the project is over.
fn is_over(on: Option<u64>) -> Op {
    Op::GroupState {
        group: group(3),
        state: GroupState::Active,
        ends: on.map(at),
    }
}

/// The project got a day with one entry and a later one with the next. An entry of a space that names the
/// place in between is judged by the first day.
#[test]
fn the_day_counts_as_it_was_at_the_place() {
    let mut kit = a_project();
    let mut places = vec![newest(&kit.state)];
    for day in [Some(1_000_000), Some(2_000_000), None] {
        assert!(kit.step(1, 1, is_over(day)).applied);
        places.push(newest(&kit.state));
    }
    let ends = [None, Some(1_000_000), Some(2_000_000), None];
    for (place, end) in places.into_iter().zip(ends) {
        let then = kit.state.at_place(place).expect("it is read");
        for now in [999_999, 1_000_000, 1_999_999, 2_000_000] {
            let over = end.is_some_and(|end| end <= now);
            let bob = if over { vec![] } else { vec![1, 2, 3] };
            let bob: Vec<_> = bob.into_iter().map(group).collect();
            assert_eq!(then.groups_of(&member(5), at(now)), bob, "{place:?}, {now}");
            // The owner stays, and is in group 4 besides.
            let owner = [1, 2, 3, 4].map(group);
            assert_eq!(then.groups_of(&member(6), at(now)), owner);
        }
    }
    // Both hear of each day. For the owner nothing is over then.
    let days = BTreeSet::from([at(1_000_000), at(2_000_000)]);
    for n in [5, 6] {
        assert_eq!(kit.state.ends_of(&member(n)), days, "member {n}");
    }
}

#[test]
fn a_day_that_comes_or_comes_earlier_is_a_loss() {
    let mut kit = a_project();
    let before = newest(&kit.state);
    let lost = |kit: &Kit| {
        let all = losses(kit, before).into_iter();
        all.map(|loss| (loss.at, loss.by, loss.groups))
            .collect::<Vec<_>>()
    };
    let with_those_above: BTreeSet<_> = [1, 2, 3].map(group).into();
    let mut expected = Vec::new();
    let everybody = Some(LostBy::Below(group(3)));
    for (op, by) in [
        (is_over(Some(2_000_000)), everybody),
        (is_over(Some(2_000_000)), None),
        (is_over(Some(3_000_000)), None),
        (is_over(Some(1_000_000)), everybody),
        (is_over(None), None),
        // Without a day an owner and a member are in the project for the same time.
        (in_group_3(6, GroupRole::Member), None),
        (in_group_3(6, GroupRole::Owner), None),
        (is_over(Some(2_000_000)), everybody),
        // From now on the day counts for him too.
        (
            in_group_3(6, GroupRole::Member),
            Some(LostBy::InGroups(member(6))),
        ),
    ] {
        assert!(kit.step(1, 1, op).applied);
        if let Some(by) = by {
            expected.push((newest(&kit.state), by, with_those_above.clone()));
        }
        assert_eq!(lost(&kit), expected);
    }
}

/// "Not read" and "he was no member" are two answers.
#[test]
fn a_place_that_was_not_read_is_no_answer_about_anybody() {
    let empty = TeamState::empty(account());
    assert_eq!(
        empty.at_place(ChainSeq::MIN).err(),
        Some(NotReadSoFar {
            asked: ChainSeq::MIN
        })
    );
    let kit = three_floors();
    let next = newest(&kit.state).next().expect("a short log");
    assert_eq!(
        kit.state.at_place(next).err(),
        Some(NotReadSoFar { asked: next })
    );
    let first = kit.state.at_place(ChainSeq::MIN).expect("the genesis");
    assert_eq!(first.member(&member(5)), None);
    assert!(first.is_active(&member(1), first.stamp()));
}

/// The entry of a member list was stamped at 1,050. The team it was made in is the one of the last entry
/// before that second.
#[test]
fn the_place_for_a_time_is_the_last_one_before_it() {
    let kit = three_floors();
    let stamp = |n: u64| kit.state.at_place(place(n)).expect("it is read").stamp();
    assert_eq!(kit.state.last_place_before(stamp(0)), None);
    assert_eq!(kit.state.last_place_before(stamp(3)), Some(place(2)));
    let a_second_later = at(stamp(3).as_secs() + 1);
    assert_eq!(kit.state.last_place_before(a_second_later), Some(place(3)));
    assert_eq!(
        kit.state.last_place_before(at(u64::MAX)),
        Some(newest(&kit.state))
    );
}

/// The rule of a company asks for two admins. Whoever reads an order of last month counts the admins of last month:
/// nobody who was only invited, suspended or out, and no app.
#[test]
fn the_admins_are_counted_as_they_were_then() {
    let mut kit = Kit::new(AccountKind::Business);
    let mut expected = vec![(newest(&kit.state), 1)];
    let mut then_there_are = |kit: &Kit, admins: usize| {
        expected.push((newest(&kit.state), admins));
    };
    assert!(kit.invite(2, Role::Admin, &[]).applied);
    then_there_are(&kit, 1);
    assert!(kit.join(2).applied);
    then_there_are(&kit, 2);
    kit.enrol(3, Role::Member, &[]);
    then_there_are(&kit, 2);
    let robot = Op::MemberInvite {
        member: member(4),
        kind: MemberKind::App,
        role: Role::Admin,
        invite_hash: secret_hash(4),
        groups: BTreeSet::new(),
        app: Some(AppSpec {
            scopes: BTreeSet::new(),
            expires_at: None,
        }),
    };
    assert!(kit.step(1, 1, robot).applied);
    assert!(kit.join(4).applied);
    then_there_are(&kit, 2);
    let role = |n: u8, role: Role| Op::MemberRole {
        member: member(n),
        role,
        admin_scope: None,
    };
    assert!(kit.step(1, 1, role(3, Role::Owner)).applied);
    then_there_are(&kit, 3);
    assert!(
        kit.step(1, 1, Op::MemberSuspend { member: member(2) })
            .applied
    );
    then_there_are(&kit, 2);
    // Member 3 stops being an owner in 500 seconds, if nobody calls it off.
    let asked = kit.next_stamp();
    let wait = Span::secs(500);
    assert!(
        kit.step_later(1, 1, role(3, Role::Member), wait).applied,
        "it waits"
    );
    then_there_are(&kit, 2);
    for (place, admins) in &expected {
        let then = kit.state.at_place(*place).expect("it is read");
        assert_eq!(then.admins(then.stamp()), *admins, "at place {place:?}");
    }
    let last = kit.state.at_place(newest(&kit.state)).expect("it is read");
    assert_eq!(last.admins(at(asked.as_secs() + 499)), 2);
    assert_eq!(last.admins(at(asked.as_secs() + 500)), 1);
}

/// An app that was let in until a certain time can do nothing from then on, and no entry says so.
#[test]
fn an_app_stops_at_its_end_without_an_entry() {
    let mut kit = Kit::new(AccountKind::Business);
    let app = Op::MemberInvite {
        member: member(7),
        kind: MemberKind::App,
        role: Role::Member,
        invite_hash: secret_hash(7),
        groups: BTreeSet::new(),
        app: Some(AppSpec {
            scopes: BTreeSet::new(),
            expires_at: Some(at(5_000)),
        }),
    };
    assert!(kit.step(1, 1, app).applied);
    assert!(kit.join(7).applied);
    let then = kit.state.at_place(newest(&kit.state)).expect("it is read");
    assert!(then.is_active(&member(7), at(4_999)));
    assert!(!then.is_active(&member(7), at(5_000)));
    assert_eq!(kit.state.ends_of(&member(7)), BTreeSet::from([at(5_000)]));
}

/// The short way to a first state gives the same past as the entry itself.
#[test]
fn a_state_that_begins_with_the_genesis_has_its_first_place() {
    let state = TeamState::genesis_state(
        account(),
        &Policy::defaults(AccountKind::Business),
        member(1),
        device(1),
        &keys(101),
        &keys(1),
        names_key(),
        hash(9),
        at(1_010),
        RestoreEpoch::ZERO,
    );
    let then = state.at_place(ChainSeq::MIN).expect("the genesis");
    assert_eq!(then.stamp(), at(1_010));
    assert!(then.is_active(&member(1), at(1_010)));
    assert_eq!(
        then.device(&device(1)).map(|found| found.state),
        Some(DeviceState::Active)
    );
    let kit = Kit::new(AccountKind::Business);
    assert_eq!(
        kit.state.at_place(ChainSeq::MIN).map(|then| then.stamp()),
        Ok(at(1_010))
    );
}
