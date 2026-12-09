//! Tests of the groups a member is in through nesting: the list of a member assertion, the answer to "is
//! this member in this group", the members of a group, the end of a membership, and the cap of the list.
//!
//! Implements planning/architecture.md section 5.11 (the assertion's groups, `is_member`) and section 7.2
//! ("membership goes up").

use azlin_seams::{AccountKind, GroupId, MemberId, Stamp};

use super::kit::{at, group, member, Kit};
use crate::effective::{ASSERTION_GROUPS_MAX, GUEST_MEMBERSHIP_GOES_UP};
use crate::ops::{GroupKind, GroupRole, Op};
use crate::roles::Role;

/// Groups 11 > 12 > 13 and 14 on the top. Member 2 is in group 13, member 3 (a guest) in group 13,
/// member 4 in group 12, member 5 in group 14.
fn setup() -> Kit {
    let mut kit = Kit::new(AccountKind::Business);
    assert!(kit.make_group(11, None).applied);
    assert!(kit.make_group(12, Some(11)).applied);
    assert!(kit.make_group(13, Some(12)).applied);
    assert!(kit.make_group(14, None).applied);
    kit.enrol(2, Role::Member, &[13]);
    kit.enrol(3, Role::Guest, &[13]);
    kit.enrol(4, Role::Member, &[12]);
    kit.enrol(5, Role::Member, &[14]);
    kit
}

fn everyone(kit: &mut Kit, n: u8) {
    assert!(kit.make_group(n, None).applied);
    assert!(
        kit.step(
            1,
            1,
            Op::GroupKind {
                group: group(n),
                kind: GroupKind::Everyone,
            },
        )
        .applied
    );
}

fn ids(list: &[u8]) -> Vec<GroupId> {
    list.iter().map(|n| group(*n)).collect()
}

fn people(list: &[u8]) -> Vec<MemberId> {
    list.iter().map(|n| member(*n)).collect()
}

/// A time after every end the tests set.
fn now() -> Stamp {
    at(100_000)
}

#[test]
fn a_member_is_in_the_groups_above_its_own_and_in_everyone() {
    let mut kit = setup();
    assert_eq!(kit.state.everyone_group(), None);
    assert_eq!(
        kit.state.effective_groups(&member(2), now()),
        ids(&[11, 12, 13])
    );
    assert_eq!(
        kit.state.effective_groups(&member(4), now()),
        ids(&[11, 12])
    );
    assert_eq!(kit.state.effective_groups(&member(5), now()), ids(&[14]));
    everyone(&mut kit, 20);
    assert_eq!(kit.state.everyone_group(), Some(group(20)));
    assert_eq!(
        kit.state.effective_groups(&member(2), now()),
        ids(&[11, 12, 13, 20])
    );
    assert_eq!(
        kit.state.effective_groups(&member(5), now()),
        ids(&[14, 20])
    );
    // The owner is in no group and is in everyone.
    assert_eq!(kit.state.effective_groups(&member(1), now()), ids(&[20]));
}

#[test]
fn a_guest_is_not_in_everyone() {
    let mut kit = setup();
    everyone(&mut kit, 20);
    let held = kit.state.effective_groups(&member(3), now());
    if GUEST_MEMBERSHIP_GOES_UP {
        assert_eq!(held, ids(&[11, 12, 13]));
    } else {
        assert_eq!(held, ids(&[13]));
    }
    assert!(!kit.state.is_effective_member(&member(3), &group(20), now()));
    assert!(kit.state.is_effective_member(&member(3), &group(13), now()));
    // A guest is in the members of its own group, not of everyone.
    assert!(kit
        .state
        .expand_group(&group(20), now())
        .iter()
        .all(|m| *m != member(3)));
    assert!(kit
        .state
        .expand_group(&group(13), now())
        .contains(&member(3)));
    // Above its group, the one switch says.
    assert_eq!(
        kit.state
            .expand_group(&group(11), now())
            .contains(&member(3)),
        GUEST_MEMBERSHIP_GOES_UP
    );
}

#[test]
fn a_member_that_is_not_active_is_in_no_group() {
    let mut kit = setup();
    everyone(&mut kit, 20);
    assert!(
        kit.step(1, 1, Op::MemberSuspend { member: member(4) })
            .applied
    );
    assert_eq!(kit.state.effective_groups(&member(4), now()), ids(&[]));
    assert!(!kit.state.is_effective_member(&member(4), &group(12), now()));
    assert!(kit
        .state
        .expand_group(&group(12), now())
        .iter()
        .all(|m| *m != member(4)));
    assert!(
        kit.step(1, 1, Op::MemberRemove { member: member(5) })
            .applied
    );
    assert_eq!(kit.state.effective_groups(&member(5), now()), ids(&[]));
    assert_eq!(kit.state.effective_groups(&member(99), now()), ids(&[]));
    assert!(!kit
        .state
        .is_effective_member(&member(99), &group(20), now()));
}

#[test]
fn a_membership_is_gone_from_its_end_and_not_before() {
    let mut kit = setup();
    assert!(kit
        .state
        .is_effective_member(&member(2), &group(11), at(4_000)));
    assert!(
        kit.step(
            1,
            1,
            Op::GroupRole {
                group: group(13),
                member: member(2),
                role: GroupRole::Member,
                ends: Some(at(5_000)),
            },
        )
        .applied
    );
    assert!(kit
        .state
        .is_effective_member(&member(2), &group(13), at(4_999)));
    assert!(!kit
        .state
        .is_effective_member(&member(2), &group(13), at(5_000)));
    assert!(!kit
        .state
        .is_effective_member(&member(2), &group(11), at(6_000)));
    assert_eq!(kit.state.effective_groups(&member(2), at(6_000)), ids(&[]));
    assert!(kit
        .state
        .expand_group(&group(11), at(6_000))
        .iter()
        .all(|m| *m != member(2)));
    assert!(kit
        .state
        .expand_group(&group(11), at(4_000))
        .contains(&member(2)));
}

#[test]
fn another_membership_keeps_a_member_in_the_groups_above() {
    let mut kit = setup();
    // Member 2 is also directly in group 12; the end of group 13 leaves group 12 and 11.
    assert!(
        kit.step(
            1,
            1,
            Op::GroupMember {
                group: group(12),
                member: member(2),
                present: true,
            },
        )
        .applied
    );
    assert!(
        kit.step(
            1,
            1,
            Op::GroupRole {
                group: group(13),
                member: member(2),
                role: GroupRole::Member,
                ends: Some(at(5_000)),
            },
        )
        .applied
    );
    assert_eq!(
        kit.state.effective_groups(&member(2), at(6_000)),
        ids(&[11, 12])
    );
}

#[test]
fn the_members_of_a_group_are_those_of_the_groups_below_it() {
    let mut kit = setup();
    everyone(&mut kit, 20);
    assert_eq!(kit.state.expand_group(&group(13), now()), people(&[2, 3]));
    assert_eq!(
        kit.state.expand_group(&group(12), now()),
        people(&[2, 3, 4])
    );
    assert_eq!(kit.state.expand_group(&group(14), now()), people(&[5]));
    // Everyone: every active person who is no guest, with no row for each.
    assert_eq!(
        kit.state.expand_group(&group(20), now()),
        people(&[1, 2, 4, 5])
    );
    assert!(kit.state.expand_group(&group(99), now()).is_empty());
}

#[test]
fn a_group_is_a_group_that_a_member_of_its_subgroup_is_in() {
    let kit = setup();
    for (who, of, expected) in [
        (2u8, 11u8, true),
        (2, 12, true),
        (2, 13, true),
        (2, 14, false),
        (4, 13, false),
        (4, 12, true),
    ] {
        assert_eq!(
            kit.state
                .is_effective_member(&member(who), &group(of), now()),
            expected,
            "member {who}, group {of}"
        );
    }
}

#[test]
fn a_list_over_the_cap_keeps_the_groups_nearest_to_the_member() {
    let mut kit = Kit::new(AccountKind::Business);
    // 64 groups on the top with 64 groups below them, and the member is in each of the lower 64.
    for n in 100..164u8 {
        assert!(kit.make_group(n, None).applied);
        assert!(kit.make_group(n + 64, Some(n)).applied);
    }
    everyone(&mut kit, 250);
    kit.enrol(2, Role::Member, &[]);
    for n in 164..228u8 {
        assert!(
            kit.step(
                1,
                1,
                Op::GroupMember {
                    group: group(n),
                    member: member(2),
                    present: true,
                },
            )
            .applied
        );
    }
    let all = kit.state.effective_groups(&member(2), now());
    assert_eq!(all.len(), 64 + 64 + 1);
    assert!(all.len() > ASSERTION_GROUPS_MAX);
    let listed = kit.state.assertion_groups(&member(2), now());
    assert!(listed.cut);
    assert_eq!(listed.ids.len(), ASSERTION_GROUPS_MAX);
    assert!(
        listed.ids.windows(2).all(|w| w[0] < w[1]),
        "sorted, no repeats"
    );
    // The 64 direct groups and everyone stay. Of the 64 groups above them, the one with the highest id goes.
    for n in 164..228u8 {
        assert!(listed.ids.contains(&group(n)), "direct group {n}");
    }
    assert!(listed.ids.contains(&group(250)));
    assert!(listed.ids.contains(&group(162)));
    assert!(!listed.ids.contains(&group(163)));
    // The full answer is still there for the verb.
    assert!(kit
        .state
        .is_effective_member(&member(2), &group(163), now()));
    // A short list is not cut.
    let small = setup();
    let few = small.state.assertion_groups(&member(2), now());
    assert!(!few.cut);
    assert_eq!(few.ids, ids(&[11, 12, 13]));
}
