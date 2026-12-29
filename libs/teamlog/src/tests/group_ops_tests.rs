//! Tests of the four group ops that sit next to the table v0 (`group_kind`, `group_rename`,
//! `group_state`, `group_role`) and of the rules they add to the old group ops: the kind of a group and
//! where it fits, the everyone group, archive and the end of a project, the role in a group and who may
//! sign by it, the end of a membership, the notice to the person, and the state hash. The tests of the old
//! ops stay as they were: a state without any of the new entries is checked and hashed exactly as before.
//!
//! Implements planning/architecture.md section 5.9 (the group ops) and section 5.3 (`reg_group`,
//! `reg_group_member`).

use std::collections::BTreeSet;

use azlin_policy::PolicyPatch;
use azlin_seams::{AccountKind, FakeScheme, MemberId, Stamp};

use super::kit::{account, at, device, group, member};
use super::signed::{trusted, SignedKit};
use crate::admit::{CrossDepartmentAdd, Invalid, Refusal, CROSS_DEPARTMENT_ADD};
use crate::authority::{row, TABLE_GROUPS_NEXT_TO_V0};
use crate::delegate::is_delegable;
use crate::effects::{Audience, PersonChange, PersonNotice, RegistryDelta, Subject};
use crate::groups::{GroupFacts, MemberFacts};
use crate::ops::{GroupKind, GroupRole, GroupState, Op, OpName, PolicyScope};
use crate::proposal::{RawEntry, Signer};
use crate::replay::replay;
use crate::roles::Role;
use crate::state::TeamState;

// ---- helpers -------------------------------------------------------------------------------------------

/// Groups 1 > 2 > 3, 4 and 5 on the top. Members: owner 1; admin 3; 5 in group 2; 6 in group 3; guest 7 in
/// group 5; 8 in no group; group admin 9 with the scope of group 4.
fn setup() -> SignedKit {
    let mut kit = SignedKit::new(AccountKind::Team);
    kit.make_group(1, None);
    kit.make_group(2, Some(1));
    kit.make_group(3, Some(2));
    kit.make_group(4, None);
    kit.make_group(5, None);
    kit.enrol(3, Role::Admin, &[], None);
    kit.enrol(5, Role::Member, &[2], None);
    kit.enrol(6, Role::Member, &[3], None);
    kit.enrol(7, Role::Guest, &[5], None);
    kit.enrol(8, Role::Member, &[], None);
    kit.enrol(9, Role::GroupAdmin, &[4], Some(4));
    kit
}

fn kind_op(g: u8, kind: GroupKind) -> Op {
    Op::GroupKind {
        group: group(g),
        kind,
    }
}

fn role_op(g: u8, m: u8, role: GroupRole, ends: Option<Stamp>) -> Op {
    Op::GroupRole {
        group: group(g),
        member: member(m),
        role,
        ends,
    }
}

fn state_op(g: u8, state: GroupState, ends: Option<Stamp>) -> Op {
    Op::GroupState {
        group: group(g),
        state,
        ends,
    }
}

fn add_op(g: u8, m: u8) -> Op {
    Op::GroupMember {
        group: group(g),
        member: member(m),
        present: true,
    }
}

fn remove_op(g: u8, m: u8) -> Op {
    Op::GroupMember {
        group: group(g),
        member: member(m),
        present: false,
    }
}

fn create_op(g: u8, parent: Option<u8>) -> Op {
    Op::GroupCreate {
        group: group(g),
        parent: parent.map(group),
    }
}

/// The refusal of an entry that must be refused.
fn refusal(kit: &mut SignedKit, device_n: u8, op: Op) -> Refusal {
    match kit.send(device_n, op.clone()) {
        Err(why) => why,
        Ok(_) => panic!("expected {op:?} to be refused"),
    }
}

fn is_args(why: &Refusal) -> bool {
    matches!(why, Refusal::Invalid(Invalid::Args(_)))
}

/// A stamp `secs` after the leader's next stamp.
fn later(kit: &SignedKit, secs: u64) -> Stamp {
    at(kit.stamp().as_secs() + secs)
}

// ---- the names and the table -------------------------------------------------------------------------

#[test]
fn the_group_ops_sit_next_to_the_twenty_of_table_v0() {
    assert_eq!(OpName::ALL.len(), 20);
    assert_eq!(OpName::GROUPS_NEXT_TO_V0.len(), 4);
    let mut words = BTreeSet::new();
    for op in OpName::ALL.iter().chain(OpName::GROUPS_NEXT_TO_V0.iter()) {
        assert!(words.insert(op.as_str()), "{op} is named twice");
        if *op != OpName::App {
            assert_eq!(OpName::from_wire(op.as_str()).ok(), Some(*op));
        }
    }
    assert_eq!(words.len(), 24);
    for word in ["group_kind", "group_rename", "group_state", "group_role"] {
        assert!(words.contains(word));
    }
    assert!(OpName::from_wire("group_delete").is_err());
}

#[test]
fn every_new_op_has_a_row_that_no_delegate_and_no_own_device_may_use() {
    for (found, op) in TABLE_GROUPS_NEXT_TO_V0
        .iter()
        .zip(OpName::GROUPS_NEXT_TO_V0)
    {
        assert_eq!(found.op, op);
        assert_eq!(row(op), found);
        assert!(!found.delegable);
        assert!(!found.own_member);
        assert!(!is_delegable(op));
    }
}

#[test]
fn the_kinds_fit_as_the_plan_says() {
    use GroupKind::{Department, Everyone, Project, Team};
    // (parent, child, fits)
    let table = [
        (Team, Team, true),
        (Team, Department, false),
        (Team, Project, true),
        (Team, Everyone, false),
        (Department, Team, true),
        (Department, Department, true),
        (Department, Project, true),
        (Department, Everyone, false),
        (Project, Team, false),
        (Project, Department, false),
        (Project, Project, false),
        (Project, Everyone, false),
        (Everyone, Team, false),
        (Everyone, Department, false),
        (Everyone, Project, false),
        (Everyone, Everyone, false),
    ];
    for (parent, child, fits) in table {
        assert_eq!(child.fits_in(parent), fits, "{child:?} in {parent:?}");
    }
    assert!(GroupRole::Member < GroupRole::Admin && GroupRole::Admin < GroupRole::Owner);
    assert!(!GroupRole::Member.administers());
    assert!(GroupRole::Admin.administers() && GroupRole::Owner.administers());
}

#[test]
fn the_rule_for_another_part_of_the_company_is_the_owners_default() {
    assert_eq!(CROSS_DEPARTMENT_ADD, CrossDepartmentAdd::OnlyForDepartments);
}

// ---- a state without the new entries is the old state --------------------------------------------------

#[test]
fn a_group_nobody_touched_is_an_active_department_and_a_plain_member() {
    let kit = setup();
    let groups = kit.state.groups();
    assert!(!groups.has_facts());
    for n in 1..=5u8 {
        assert_eq!(groups.facts_of(&group(n)), GroupFacts::default());
        assert_eq!(groups.kind_of(&group(n)), GroupKind::Department);
    }
    assert_eq!(
        groups.member_facts(&group(2), &member(5)),
        MemberFacts::default()
    );
    assert!(kit.state.view().group_facts.is_empty());
    assert!(kit.state.view().member_facts.is_empty());
}

#[test]
fn the_state_hash_reads_the_facts_only_when_there_are_any() {
    let mut kit = setup();
    let plain = kit.state.state_hash();
    let bytes = kit.state.canonical_bytes();
    let seq = kit
        .state
        .groups()
        .get(&group(2))
        .map(|found| found.log_seq)
        .expect("group 2");
    let team = GroupFacts::new(GroupKind::Team, GroupState::Active, None);
    assert!(kit.state.groups.set_facts(&group(2), team, seq));
    assert_ne!(kit.state.state_hash(), plain);
    // The default is not stored: the state is the old state again, byte for byte.
    assert!(kit
        .state
        .groups
        .set_facts(&group(2), GroupFacts::default(), seq));
    assert_eq!(kit.state.state_hash(), plain);
    assert_eq!(kit.state.canonical_bytes(), bytes);
    // The same for a role.
    let admin = MemberFacts::new(GroupRole::Admin, None);
    assert!(kit
        .state
        .groups
        .set_member_facts(&group(2), &member(5), admin));
    assert_ne!(kit.state.state_hash(), plain);
    assert!(kit
        .state
        .groups
        .set_member_facts(&group(2), &member(5), MemberFacts::default()));
    assert_eq!(kit.state.canonical_bytes(), bytes);
}

#[test]
fn the_ends_of_a_group_and_of_a_membership_are_in_the_hash() {
    let mut kit = setup();
    let seq = kit
        .state
        .groups()
        .get(&group(5))
        .map(|found| found.log_seq)
        .expect("group 5");
    let project = |ends| GroupFacts::new(GroupKind::Project, GroupState::Active, ends);
    assert!(kit.state.groups.set_facts(&group(5), project(None), seq));
    let none = kit.state.state_hash();
    assert!(kit
        .state
        .groups
        .set_facts(&group(5), project(Some(at(5_000))), seq));
    let some = kit.state.state_hash();
    assert_ne!(none, some);
    let facts = |ends| MemberFacts::new(GroupRole::Member, ends);
    assert!(kit
        .state
        .groups
        .set_member_facts(&group(2), &member(5), facts(Some(at(9)))));
    assert_ne!(kit.state.state_hash(), some);
}

#[test]
fn a_plain_member_signs_none_of_the_group_ops() {
    let mut kit = setup();
    let ops = [
        create_op(40, Some(2)),
        add_op(2, 8),
        Op::GroupMove {
            group: group(3),
            new_parent: group(4),
        },
        Op::PolicySet {
            scope: PolicyScope::Group(group(2)),
            patch: PolicyPatch::none(),
        },
        kind_op(3, GroupKind::Team),
        Op::GroupRename { group: group(3) },
        state_op(3, GroupState::Archived, None),
        role_op(3, 6, GroupRole::Member, None),
    ];
    for op in ops {
        let name = op.name();
        // Member 6 is a plain member of group 3; member 8 is in no group.
        for signer in [6u8, 8] {
            assert_eq!(
                refusal(&mut kit, signer, op.clone()),
                Refusal::RoleMaySignNo {
                    op: name,
                    role: Some(Role::Member)
                }
            );
        }
    }
    // A member role in the group is no admin role either.
    kit.must(1, role_op(3, 6, GroupRole::Member, None));
    assert_eq!(
        refusal(&mut kit, 6, add_op(3, 8)),
        Refusal::RoleMaySignNo {
            op: OpName::GroupMember,
            role: Some(Role::Member)
        }
    );
}

// ---- group_kind ------------------------------------------------------------------------------------

#[test]
fn a_kind_must_fit_the_parent_and_the_children() {
    let mut kit = setup();
    // Bottom up: a team may sit in a department and may hold a team.
    kit.must(1, kind_op(3, GroupKind::Team));
    kit.must(1, kind_op(2, GroupKind::Team));
    kit.must(1, kind_op(1, GroupKind::Team));
    assert_eq!(kit.state.groups().kind_of(&group(2)), GroupKind::Team);
    // A department does not sit in a team.
    assert!(is_args(&refusal(
        &mut kit,
        1,
        kind_op(3, GroupKind::Department)
    )));
    // A group that holds a group is no project.
    assert!(is_args(&refusal(
        &mut kit,
        1,
        kind_op(2, GroupKind::Project)
    )));
    // A project holds no group, and nothing is made under it.
    kit.must(1, kind_op(4, GroupKind::Project));
    assert!(is_args(&refusal(&mut kit, 1, create_op(41, Some(4)))));
    assert!(is_args(&refusal(
        &mut kit,
        1,
        Op::GroupMove {
            group: group(2),
            new_parent: group(4)
        }
    )));
    // A team under a team, a project under a team: both fit.
    kit.must(1, create_op(42, Some(1)));
    kit.must(1, kind_op(42, GroupKind::Project));
    // The state shows it.
    assert_eq!(
        kit.state.view().group_facts.len(),
        5,
        "groups 1, 2, 3, 4 and 42 differ from the default"
    );
}

#[test]
fn a_team_has_no_guest_and_a_department_is_as_in_v0() {
    let mut kit = setup();
    // Group 5 holds the guest 7.
    assert!(is_args(&refusal(&mut kit, 1, kind_op(5, GroupKind::Team))));
    kit.must(1, kind_op(4, GroupKind::Team));
    assert!(is_args(&refusal(&mut kit, 1, add_op(4, 7))));
    // A department took a guest before the kinds existed and still does; so does a project.
    kit.must(1, add_op(1, 7));
    kit.must(1, kind_op(5, GroupKind::Project));
    kit.must(1, add_op(5, 8));
    assert_eq!(kit.state.groups().kind_of(&group(5)), GroupKind::Project);
}

#[test]
fn the_effects_of_a_kind_are_one_delta_and_one_notice() {
    let mut kit = setup();
    let fx = kit.send(1, kind_op(3, GroupKind::Team)).expect("admitted");
    let at_seq = kit
        .state
        .groups()
        .get(&group(3))
        .map(|found| found.log_seq)
        .expect("group 3");
    assert_eq!(
        fx.registry,
        vec![RegistryDelta::GroupFacts {
            group: group(3),
            kind: GroupKind::Team,
            state: GroupState::Active,
            ends: None,
            log_seq: at_seq,
        }]
    );
    assert_eq!(fx.notices.len(), 1);
    assert_eq!(fx.notices[0].op, OpName::GroupKind);
    assert_eq!(fx.notices[0].subject, Subject::Group(group(3)));
    assert_eq!(fx.notices[0].audience, Audience::AllAdmins);
    assert!(fx.persons.is_empty());
    // Back to a department: the facts are the default again and nothing is stored.
    kit.must(1, kind_op(3, GroupKind::Department));
    assert!(!kit.state.groups().has_facts());
}

#[test]
fn a_kind_of_a_group_that_does_not_exist_is_an_unknown_subject() {
    let mut kit = setup();
    assert_eq!(
        refusal(&mut kit, 1, kind_op(99, GroupKind::Team)),
        Refusal::SubjectUnknown
    );
}

// ---- the everyone group ----------------------------------------------------------------------------

#[test]
fn the_everyone_group_is_one_on_the_top_with_nothing_in_it() {
    let mut kit = setup();
    kit.make_group(6, None);
    // Only an owner or an admin makes it: a group admin of another scope may not, and a group with a
    // direct member, a group below it, a parent or a policy patch is no everyone group.
    assert_eq!(
        refusal(&mut kit, 9, kind_op(4, GroupKind::Everyone)),
        Refusal::OutOfScope {
            op: OpName::GroupKind
        }
    );
    assert!(is_args(&refusal(
        &mut kit,
        1,
        kind_op(4, GroupKind::Everyone)
    )));
    assert!(is_args(&refusal(
        &mut kit,
        1,
        kind_op(3, GroupKind::Everyone)
    )));
    assert!(is_args(&refusal(
        &mut kit,
        1,
        kind_op(1, GroupKind::Everyone)
    )));
    // An admin makes it.
    kit.must(3, kind_op(6, GroupKind::Everyone));
    assert_eq!(kit.state.groups().kind_of(&group(6)), GroupKind::Everyone);
    // There is one.
    kit.make_group(7, None);
    assert!(is_args(&refusal(
        &mut kit,
        1,
        kind_op(7, GroupKind::Everyone)
    )));
}

#[test]
fn the_everyone_group_keeps_its_kind_and_takes_no_change() {
    let mut kit = setup();
    kit.make_group(6, None);
    kit.must(1, kind_op(6, GroupKind::Everyone));
    // Not another kind, not a rename, not an archive, no direct member, no group in it, not moved into,
    // no policy patch.
    assert!(is_args(&refusal(&mut kit, 1, kind_op(6, GroupKind::Team))));
    let rename = kit.entry(
        Signer::Device(device(1)),
        Op::GroupRename { group: group(6) },
        &[],
        Vec::new(),
        Some(vec![1, 2, 3]),
    );
    match kit.push(rename) {
        Err(why) => assert!(is_args(&why), "{why}"),
        Ok(_) => panic!("the everyone group is never renamed"),
    }
    assert!(is_args(&refusal(
        &mut kit,
        1,
        state_op(6, GroupState::Archived, None)
    )));
    assert!(is_args(&refusal(&mut kit, 1, add_op(6, 8))));
    assert!(is_args(&refusal(&mut kit, 1, create_op(60, Some(6)))));
    assert!(is_args(&refusal(
        &mut kit,
        1,
        Op::GroupMove {
            group: group(2),
            new_parent: group(6)
        }
    )));
    assert!(is_args(&refusal(
        &mut kit,
        1,
        Op::PolicySet {
            scope: PolicyScope::Group(group(6)),
            patch: PolicyPatch::none()
        }
    )));
    // Saying it again changes nothing and is admitted.
    kit.must(1, kind_op(6, GroupKind::Everyone));
}

// ---- group_rename ----------------------------------------------------------------------------------

#[test]
fn a_rename_carries_the_new_sealed_name_and_changes_the_row() {
    let mut kit = setup();
    assert!(is_args(&refusal(
        &mut kit,
        1,
        Op::GroupRename { group: group(3) }
    )));
    let entry = kit.entry(
        Signer::Device(device(1)),
        Op::GroupRename { group: group(3) },
        &[],
        Vec::new(),
        Some(vec![7, 7, 7]),
    );
    let fx = kit.push(entry).expect("admitted");
    let row_after = kit.state.groups().get(&group(3)).cloned().expect("group 3");
    assert_eq!(row_after.name_sealed, Some(vec![7, 7, 7]));
    assert_eq!(row_after.parent, Some(group(2)));
    assert_eq!(fx.registry, vec![RegistryDelta::Group(row_after)]);
    assert_eq!(fx.notices[0].subject, Subject::Group(group(3)));
    // The kind did not move.
    assert!(!kit.state.groups().has_facts());
}

// ---- group_state ---------------------------------------------------------------------------------

#[test]
fn an_archived_group_takes_no_new_member_and_can_be_restored() {
    let mut kit = setup();
    kit.must(1, state_op(3, GroupState::Archived, None));
    assert_eq!(
        kit.state.groups().facts_of(&group(3)).state,
        GroupState::Archived
    );
    assert!(is_args(&refusal(&mut kit, 1, add_op(3, 8))));
    // A member may still leave, and the group keeps its place in the tree.
    kit.must(1, remove_op(3, 6));
    assert!(kit.state.groups().contains(&group(3)));
    kit.must(1, state_op(3, GroupState::Active, None));
    kit.must(1, add_op(3, 8));
    assert!(!kit.state.groups().has_facts());
}

#[test]
fn only_a_project_has_an_end_and_it_lies_ahead() {
    let mut kit = setup();
    let soon = later(&kit, 1_000);
    assert!(is_args(&refusal(
        &mut kit,
        1,
        state_op(3, GroupState::Active, Some(soon))
    )));
    kit.must(1, kind_op(5, GroupKind::Project));
    assert!(is_args(&refusal(
        &mut kit,
        1,
        state_op(5, GroupState::Active, Some(at(5)))
    )));
    let fx = kit
        .send(1, state_op(5, GroupState::Active, Some(soon)))
        .expect("admitted");
    match fx.registry.as_slice() {
        [RegistryDelta::GroupFacts {
            group: g,
            kind,
            state,
            ends,
            ..
        }] => {
            assert_eq!(*g, group(5));
            assert_eq!(*kind, GroupKind::Project);
            assert_eq!(*state, GroupState::Active);
            assert_eq!(*ends, Some(soon));
        }
        other => panic!("one GroupFacts delta, got {other:?}"),
    }
    // The day is taken away first. Then the project can become something else.
    let department = kind_op(5, GroupKind::Department);
    assert!(is_args(&refusal(&mut kit, 1, department.clone())));
    kit.must(1, state_op(5, GroupState::Active, None));
    kit.must(1, department);
    assert!(!kit.state.groups().has_facts());
}

/// Group 5 is a project. Member 5 owns it, member 8 is an admin of it, and guest 7 and member 6 are in it.
fn project() -> SignedKit {
    let mut kit = setup();
    kit.must(1, kind_op(5, GroupKind::Project));
    for m in [5, 6, 8] {
        kit.must(1, add_op(5, m));
    }
    kit.must(1, role_op(5, 5, GroupRole::Owner, None));
    kit.must(1, role_op(5, 8, GroupRole::Admin, None));
    kit
}

/// Everybody who is in the project (group 5) at the leader's next stamp.
fn in_the_project(kit: &SignedKit) -> Vec<MemberId> {
    kit.state.expand_group(&group(5), kit.stamp())
}

/// The owner stays, because somebody has to be able to put the files away or to give the project more time.
#[test]
fn from_its_end_day_a_project_gives_access_to_its_owner_only() {
    let mut kit = project();
    let everybody = [5, 6, 7, 8].map(member);
    let day = later(&kit, 1_000);
    kit.must(5, state_op(5, GroupState::Active, Some(day)));
    assert_eq!(in_the_project(&kit), everybody);
    kit.advance(2_000);
    let now = kit.stamp();
    assert_eq!(in_the_project(&kit), [member(5)]);
    for n in [6, 7, 8] {
        let role = kit.state.groups().role_in(&group(5), &member(n), now);
        assert_eq!(role, None, "member {n}");
        let is_in = kit.state.is_effective_member(&member(n), &group(5), now);
        assert!(!is_in, "member {n}");
    }
    // What somebody has without the project stays.
    assert!(kit.state.is_effective_member(&member(6), &group(3), now));
    // An admin of the project is none any more. The memberships themselves stay in the log.
    assert_eq!(
        refusal(&mut kit, 8, remove_op(5, 6)),
        Refusal::RoleMaySignNo {
            op: OpName::GroupMember,
            role: Some(Role::Member)
        }
    );
    let there = kit.state.groups().members_of(&group(5));
    assert_eq!(there.map(BTreeSet::len), Some(everybody.len()));
}

#[test]
fn a_later_day_gives_the_access_back() {
    let mut kit = project();
    let before = in_the_project(&kit);
    let day = later(&kit, 1_000);
    kit.must(5, state_op(5, GroupState::Active, Some(day)));
    kit.advance(2_000);
    assert_eq!(in_the_project(&kit).len(), 1);
    let new_day = later(&kit, 1_000);
    kit.must(5, state_op(5, GroupState::Active, Some(new_day)));
    assert_eq!(in_the_project(&kit), before);
    // The end that a membership was given for itself is not moved with it.
    let own_end = later(&kit, 100);
    kit.must(5, role_op(5, 6, GroupRole::Member, Some(own_end)));
    kit.must(5, state_op(5, GroupState::Active, None));
    kit.advance(2_000);
    assert_eq!(in_the_project(&kit), [5, 7, 8].map(member));
}

/// The day needs an owner. An admin of the project may set its kind, and with another kind it would have no
/// day.
#[test]
fn an_admin_of_a_project_cannot_take_its_day_away() {
    let mut kit = project();
    let day = later(&kit, 100_000);
    kit.must(5, state_op(5, GroupState::Active, Some(day)));
    assert_eq!(
        refusal(&mut kit, 8, state_op(5, GroupState::Active, None)),
        Refusal::RoleMaySignNo {
            op: OpName::GroupState,
            role: Some(Role::Member)
        }
    );
    for kind in [GroupKind::Team, GroupKind::Department, GroupKind::Everyone] {
        for signer in [8, 5, 1] {
            let why = refusal(&mut kit, signer, kind_op(5, kind));
            assert!(is_args(&why), "{kind:?} by {signer}: {why:?}");
        }
    }
    let facts = kit.state.groups().facts_of(&group(5));
    assert_eq!(facts.end_to_show(), Some(day));
    // To say once more that it is a project changes nothing.
    kit.must(8, kind_op(5, GroupKind::Project));
    assert_eq!(kit.state.groups().facts_of(&group(5)), facts);
}

/// To archive a project that is over, the entry says its day once more. With a new day in between everybody
/// would have the access back.
#[test]
fn a_project_that_has_ended_can_be_archived_and_stays_ended() {
    let mut kit = project();
    let day = later(&kit, 1_000);
    kit.must(5, state_op(5, GroupState::Active, Some(day)));
    kit.advance(2_000);
    let another = at(day.as_secs() + 1);
    let with_another = state_op(5, GroupState::Archived, Some(another));
    assert!(is_args(&refusal(&mut kit, 5, with_another)));
    kit.must(5, state_op(5, GroupState::Archived, Some(day)));
    let facts = GroupFacts::new(GroupKind::Project, GroupState::Archived, Some(day));
    assert_eq!(kit.state.groups().facts_of(&group(5)), facts);
    assert_eq!(in_the_project(&kit), [member(5)]);
}

// ---- group_role ----------------------------------------------------------------------------------

#[test]
fn a_role_goes_to_a_direct_member_who_is_a_person_and_no_guest() {
    let mut kit = setup();
    // Member 8 is in no group; 6 is a member of group 3, not of group 2.
    assert_eq!(
        refusal(&mut kit, 1, role_op(2, 8, GroupRole::Admin, None)),
        Refusal::SubjectUnknown
    );
    assert_eq!(
        refusal(&mut kit, 1, role_op(2, 6, GroupRole::Admin, None)),
        Refusal::SubjectUnknown
    );
    assert_eq!(
        refusal(&mut kit, 1, role_op(2, 99, GroupRole::Admin, None)),
        Refusal::SubjectUnknown
    );
    // A guest is no admin of a group, but is a member of it all the same.
    assert!(is_args(&refusal(
        &mut kit,
        1,
        role_op(5, 7, GroupRole::Admin, None)
    )));
    kit.must(1, role_op(5, 7, GroupRole::Member, None));
    // The end of a membership lies ahead.
    assert!(is_args(&refusal(
        &mut kit,
        1,
        role_op(2, 5, GroupRole::Member, Some(at(5)))
    )));
    let end = later(&kit, 500);
    kit.must(1, role_op(2, 5, GroupRole::Member, Some(end)));
    assert_eq!(
        kit.state.groups().member_facts(&group(2), &member(5)),
        MemberFacts::new(GroupRole::Member, Some(end))
    );
}

#[test]
fn a_role_notices_the_person_and_changes_one_row() {
    let mut kit = setup();
    let fx = kit
        .send(1, role_op(2, 5, GroupRole::Admin, None))
        .expect("admitted");
    assert_eq!(
        fx.registry,
        vec![RegistryDelta::GroupRole {
            group: group(2),
            member: member(5),
            role: GroupRole::Admin,
            ends: None,
        }]
    );
    assert_eq!(
        fx.persons,
        vec![PersonNotice {
            op: OpName::GroupRole,
            group: group(2),
            member: member(5),
            change: PersonChange::RoleChanged(GroupRole::Admin),
        }]
    );
    assert_eq!(fx.notices.len(), 1);
    assert_eq!(fx.notices[0].subject, Subject::Group(group(2)));
    assert_eq!(
        kit.state
            .groups()
            .role_in(&group(2), &member(5), kit.stamp()),
        Some(GroupRole::Admin)
    );
    // Back to a plain member: nothing is stored.
    kit.must(1, role_op(2, 5, GroupRole::Member, None));
    assert!(!kit.state.groups().has_facts());
}

#[test]
fn a_person_is_noticed_when_added_and_when_removed() {
    let mut kit = setup();
    let added = kit.send(1, add_op(3, 8)).expect("admitted");
    assert_eq!(
        added.persons,
        vec![PersonNotice {
            op: OpName::GroupMember,
            group: group(3),
            member: member(8),
            change: PersonChange::Added,
        }]
    );
    assert_eq!(added.notices.len(), 1);
    assert_eq!(added.notices[0].audience, Audience::AllAdmins);
    let removed = kit.send(1, remove_op(3, 8)).expect("admitted");
    assert_eq!(
        removed.persons,
        vec![PersonNotice {
            op: OpName::GroupMember,
            group: group(3),
            member: member(8),
            change: PersonChange::Removed,
        }]
    );
    // Every other entry leaves the list empty.
    let other = kit.send(1, kind_op(3, GroupKind::Team)).expect("admitted");
    assert!(other.persons.is_empty());
}

#[test]
fn leaving_a_group_takes_the_role_with_it() {
    let mut kit = setup();
    kit.must(1, role_op(3, 6, GroupRole::Owner, None));
    assert!(kit.state.groups().has_facts());
    kit.must(1, remove_op(3, 6));
    assert!(!kit.state.groups().has_facts());
    kit.must(1, add_op(3, 6));
    assert_eq!(
        kit.state.groups().member_facts(&group(3), &member(6)),
        MemberFacts::default()
    );
    // The same when the member is removed from the account.
    kit.must(1, role_op(3, 6, GroupRole::Admin, None));
    kit.must(1, Op::MemberRemove { member: member(6) });
    assert!(!kit.state.groups().has_facts());
}

// ---- who may sign by a role in a group ---------------------------------------------------------------

#[test]
fn an_admin_of_a_group_acts_on_it_and_on_every_group_below() {
    let mut kit = setup();
    kit.must(1, role_op(2, 5, GroupRole::Admin, None));
    // It adds a person, makes a group inside, names its kind and renames it, below group 2.
    kit.must(5, add_op(3, 8));
    kit.must(5, create_op(30, Some(3)));
    kit.must(5, kind_op(30, GroupKind::Team));
    let rename = kit.entry(
        Signer::Device(device(5)),
        Op::GroupRename { group: group(30) },
        &[],
        Vec::new(),
        Some(vec![4]),
    );
    kit.push(rename).expect("an admin renames a group below");
    kit.must(5, remove_op(3, 8));
    // It may set a plain member's end, and may not make an admin.
    let end = later(&kit, 500);
    kit.must(5, role_op(3, 6, GroupRole::Member, Some(end)));
    assert_eq!(
        refusal(&mut kit, 5, role_op(3, 6, GroupRole::Admin, None)),
        Refusal::RoleMaySignNo {
            op: OpName::GroupRole,
            role: Some(Role::Member)
        }
    );
    // It does not archive: that is for an owner.
    assert_eq!(
        refusal(&mut kit, 5, state_op(3, GroupState::Archived, None)),
        Refusal::RoleMaySignNo {
            op: OpName::GroupState,
            role: Some(Role::Member)
        }
    );
}

#[test]
fn a_role_acts_down_the_tree_and_never_up_or_beside() {
    let mut kit = setup();
    kit.must(1, role_op(3, 6, GroupRole::Admin, None));
    // Member 6 is an admin of group 3: it acts there ...
    kit.must(6, add_op(3, 8));
    kit.must(6, remove_op(3, 8));
    // ... and not in group 2 above it, not in group 4 beside, and makes no group on the top.
    for g in [2u8, 4] {
        assert_eq!(
            refusal(&mut kit, 6, add_op(g, 8)),
            Refusal::OutOfScope {
                op: OpName::GroupMember
            }
        );
    }
    assert_eq!(
        refusal(&mut kit, 6, create_op(50, None)),
        Refusal::OutOfScope {
            op: OpName::GroupCreate
        }
    );
    assert_eq!(
        refusal(&mut kit, 6, kind_op(2, GroupKind::Team)),
        Refusal::OutOfScope {
            op: OpName::GroupKind
        }
    );
    // A policy of the account is for an owner or an admin.
    assert_eq!(
        refusal(
            &mut kit,
            6,
            Op::PolicySet {
                scope: PolicyScope::Account,
                patch: PolicyPatch::none()
            }
        ),
        Refusal::RoleMaySignNo {
            op: OpName::PolicySet,
            role: Some(Role::Member)
        }
    );
    // A group of its own part may not be moved out of it.
    assert_eq!(
        refusal(
            &mut kit,
            6,
            Op::GroupMove {
                group: group(3),
                new_parent: group(4)
            }
        ),
        Refusal::OutOfScope {
            op: OpName::GroupMove
        }
    );
}

#[test]
fn an_owner_of_a_group_names_admins_and_archives_what_is_below() {
    let mut kit = setup();
    kit.must(1, role_op(2, 5, GroupRole::Owner, None));
    kit.must(5, role_op(3, 6, GroupRole::Admin, None));
    kit.must(5, state_op(3, GroupState::Archived, None));
    kit.must(5, state_op(3, GroupState::Active, None));
    // Member 6 is an admin now: it adds a person, and it cannot make another admin.
    kit.must(6, add_op(3, 8));
    assert_eq!(
        refusal(&mut kit, 6, role_op(3, 8, GroupRole::Admin, None)),
        Refusal::RoleMaySignNo {
            op: OpName::GroupRole,
            role: Some(Role::Member)
        }
    );
    // An admin is not demoted by an admin, but by an owner.
    assert_eq!(
        refusal(&mut kit, 6, role_op(3, 6, GroupRole::Member, None)),
        Refusal::RoleMaySignNo {
            op: OpName::GroupRole,
            role: Some(Role::Member)
        }
    );
    kit.must(5, role_op(3, 6, GroupRole::Member, None));
    // The owner of group 2 does not reach group 4.
    assert_eq!(
        refusal(&mut kit, 5, state_op(4, GroupState::Archived, None)),
        Refusal::OutOfScope {
            op: OpName::GroupState
        }
    );
}

#[test]
fn the_end_of_a_membership_ends_the_role_too() {
    let mut kit = setup();
    let end = later(&kit, 300);
    kit.must(1, role_op(2, 5, GroupRole::Admin, Some(end)));
    kit.must(5, add_op(3, 8));
    kit.advance(1_000);
    // The membership is over for every view, and the role with it.
    assert_eq!(
        kit.state
            .groups()
            .role_in(&group(2), &member(5), kit.stamp()),
        None
    );
    assert_eq!(
        refusal(&mut kit, 5, remove_op(3, 8)),
        Refusal::RoleMaySignNo {
            op: OpName::GroupMember,
            role: Some(Role::Member)
        }
    );
}

#[test]
fn a_removed_member_signs_nothing_by_a_role() {
    let mut kit = setup();
    kit.must(1, role_op(2, 5, GroupRole::Admin, None));
    kit.must(1, Op::MemberRemove { member: member(5) });
    // A removed member's device signs nothing at all.
    assert!(kit.send(5, add_op(3, 8)).is_err());
}

#[test]
fn an_account_group_admin_keeps_its_scope_and_the_rule_for_departments() {
    let mut kit = setup();
    // Member 9 is a group admin with the scope of group 4; member 6 belongs to group 3, outside it.
    assert_eq!(
        refusal(&mut kit, 9, add_op(4, 6)),
        Refusal::OutOfScope {
            op: OpName::GroupMember
        }
    );
    // A team or a project takes any person (`OnlyForDepartments`), and the group admin sets the kind.
    kit.must(9, kind_op(4, GroupKind::Team));
    kit.must(9, add_op(4, 6));
    // The scope of the account role holds for the new ops too.
    assert_eq!(
        refusal(&mut kit, 9, kind_op(1, GroupKind::Team)),
        Refusal::OutOfScope {
            op: OpName::GroupKind
        }
    );
}

#[test]
fn a_move_by_a_role_in_a_group_stays_in_its_subtrees() {
    let mut kit = setup();
    kit.must(1, add_op(1, 5));
    kit.must(1, role_op(1, 5, GroupRole::Admin, None));
    // Member 5 administers group 1 and so groups 2 and 3, and may move group 3 inside group 1.
    kit.must(5, create_op(31, Some(1)));
    kit.must(
        5,
        Op::GroupMove {
            group: group(3),
            new_parent: group(31),
        },
    );
    // It does not reach group 4 as a parent.
    assert_eq!(
        refusal(
            &mut kit,
            5,
            Op::GroupMove {
                group: group(3),
                new_parent: group(4)
            }
        ),
        Refusal::OutOfScope {
            op: OpName::GroupMove
        }
    );
}

// ---- the log replays ---------------------------------------------------------------------------------

#[test]
fn a_log_with_the_new_ops_replays_to_the_same_state() {
    let mut kit = setup();
    kit.must(1, role_op(2, 5, GroupRole::Owner, None));
    kit.must(5, kind_op(3, GroupKind::Team));
    kit.must(5, add_op(3, 8));
    kit.must(5, role_op(3, 8, GroupRole::Admin, None));
    kit.must(1, kind_op(5, GroupKind::Project));
    let end = later(&kit, 100_000);
    kit.must(1, state_op(5, GroupState::Active, Some(end)));
    kit.must(5, state_op(3, GroupState::Archived, None));
    kit.must(5, remove_op(3, 6));
    let entries: Vec<RawEntry> = kit.log.iter().map(|(entry, _)| entry.clone()).collect();
    let stamps: Vec<Stamp> = kit.log.iter().map(|(_, stamp)| *stamp).collect();
    let replayed = replay(
        TeamState::empty(account(), AccountKind::Team),
        &entries,
        &FakeScheme,
        &trusted(),
        kit.decoder(),
        &stamps,
    )
    .unwrap_or_else(|(position, why)| panic!("replay refused entry {position}: {why}"));
    assert_eq!(replayed.state_hash(), kit.state.state_hash());
    assert_eq!(replayed, kit.state);
    assert_eq!(
        replayed.view().group_facts.len(),
        kit.state.view().group_facts.len()
    );
}
