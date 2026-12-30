//! Tests of the directory read from the log: the rows, the names, the time of a membership, the feed, and
//! that the directory and the state answer the nested questions in the same way.
//!
//! Implements planning/architecture.md section 5.3 and section 5.11.

use azlin_seams::{AccountKind, Stamp};
use azul_directory::{Change, Directory, GroupKind as DirKind, Role as DirRole};

use super::kit::{at, group, member, Kit};
use crate::directory::DisplayNames;
use crate::effective::GUEST_MEMBERSHIP_GOES_UP;
use crate::ops::{GroupKind, GroupRole, GroupState, Op};
use crate::roles::Role;

/// Groups 11 > 12 > 13, 14 and the everyone group 20. Member 2 in group 13, guest 3 in group 13, member 4
/// in group 12 (suspended later), member 5 in group 14 and in group 13 until the stamp 5000.
fn setup() -> Kit {
    let mut kit = Kit::new(AccountKind::Business);
    assert!(kit.make_group(11, None).applied);
    assert!(kit.make_group(12, Some(11)).applied);
    assert!(kit.make_group(13, Some(12)).applied);
    assert!(kit.make_group(14, None).applied);
    assert!(kit.make_group(20, None).applied);
    for (n, kind) in [
        (12u8, GroupKind::Team),
        (13, GroupKind::Project),
        (20, GroupKind::Everyone),
    ] {
        assert!(
            kit.step(
                1,
                1,
                Op::GroupKind {
                    group: group(n),
                    kind
                }
            )
            .applied
        );
    }
    kit.enrol(2, Role::Member, &[13]);
    kit.enrol(3, Role::Guest, &[13]);
    kit.enrol(4, Role::Member, &[12]);
    kit.enrol(5, Role::Helpdesk, &[14, 13]);
    assert!(
        kit.step(
            1,
            1,
            Op::GroupRole {
                group: group(13),
                member: member(5),
                role: GroupRole::Member,
                ends: Some(at(5_000)),
            },
        )
        .applied
    );
    assert!(
        kit.step(1, 1, Op::MemberSuspend { member: member(4) })
            .applied
    );
    kit
}

fn names() -> DisplayNames {
    let mut names = DisplayNames::default();
    names.members.insert(member(2), "Ana".to_string());
    names.groups.insert(group(12), "Docs".to_string());
    names
}

#[test]
fn the_directory_has_the_people_with_roles_and_keys_and_the_groups_with_kinds() {
    let kit = setup();
    let directory = kit
        .state
        .directory(at(1_000), &names())
        .expect("a small directory");
    let people = directory.members();
    assert_eq!(people.len(), 5);
    let ana = directory.member(&member(2).to_string()).expect("member 2");
    assert_eq!(ana.display_name, "Ana");
    assert_eq!(ana.role, DirRole::Member);
    assert!(ana.active);
    assert_eq!(
        ana.managed,
        Some(kit.state.member(&member(2)).expect("m2").managed)
    );
    // The keys are those of the device of the log.
    let owner_of_device = member(2);
    let device = kit
        .state
        .devices_of(&owner_of_device)
        .next()
        .expect("a device");
    assert_eq!(ana.devices.len(), 1);
    assert_eq!(ana.devices[0].id, device.id.to_string());
    assert_eq!(ana.devices[0].sign, device.keys.signer().to_bytes());
    assert_eq!(ana.devices[0].seal, device.keys.columns().kem_pub());
    // A name that is not there is empty. A suspended member is listed and not active.
    let guest = directory.member(&member(3).to_string()).expect("member 3");
    assert_eq!(guest.display_name, "");
    assert_eq!(guest.role, DirRole::Guest);
    let suspended = directory.member(&member(4).to_string()).expect("member 4");
    assert!(!suspended.active);
    // The groups.
    assert_eq!(directory.groups().len(), 5);
    let docs = directory.group(&group(12).to_string()).expect("group 12");
    assert_eq!(docs.name, "Docs");
    assert_eq!(docs.kind, DirKind::Team);
    assert_eq!(docs.parent, Some(group(11).to_string()));
    assert!(!docs.archived);
    let top = directory.group(&group(11).to_string()).expect("group 11");
    assert_eq!(top.kind, DirKind::Department);
    assert_eq!(top.parent, None);
    assert_eq!(
        directory
            .group(&group(13).to_string())
            .expect("group 13")
            .kind,
        DirKind::Project
    );
    assert_eq!(
        directory
            .group(&group(20).to_string())
            .expect("group 20")
            .kind,
        DirKind::Everyone
    );
}

#[test]
fn an_archived_group_is_listed_as_archived() {
    let mut kit = setup();
    assert!(
        kit.step(
            1,
            1,
            Op::GroupState {
                group: group(14),
                state: GroupState::Archived,
                ends: None
            }
        )
        .applied
    );
    let directory = kit.state.directory(at(1_000), &names()).expect("directory");
    assert!(
        directory
            .group(&group(14).to_string())
            .expect("group")
            .archived
    );
    assert!(directory
        .expand(&group(14).to_string())
        .contains(&member(5).to_string()));
}

#[test]
fn a_membership_that_has_ended_is_not_in_the_directory_of_that_time() {
    let kit = setup();
    let before = kit.state.directory(at(4_000), &names()).expect("directory");
    let after = kit.state.directory(at(6_000), &names()).expect("directory");
    let five = member(5).to_string();
    assert!(before.expand(&group(13).to_string()).contains(&five));
    assert!(!after.expand(&group(13).to_string()).contains(&five));
    // Its other group stays.
    assert!(after.is_member(&five, &group(14).to_string()));
    assert!(!after.is_member(&five, &group(12).to_string()));
}

#[test]
#[allow(clippy::assertions_on_constants)]
fn the_directory_and_the_state_answer_the_nested_questions_the_same_way() {
    assert!(
        GUEST_MEMBERSHIP_GOES_UP,
        "the directory takes a guest into the groups above its own: change azul-directory with the switch"
    );
    let kit = setup();
    for now in [at(1_000), at(4_999), at(5_000), at(100_000)] {
        let directory = kit.state.directory(now, &names()).expect("directory");
        for id in (1..=6u8).map(member) {
            let as_text = id.to_string();
            let from_state: Vec<String> = kit
                .state
                .effective_groups(&id, now)
                .iter()
                .map(ToString::to_string)
                .collect();
            assert_eq!(
                directory.groups_of(&as_text),
                from_state,
                "groups of {id} at {now:?}"
            );
            for g in (11..=14u8).chain([20, 99]).map(group) {
                assert_eq!(
                    directory.is_member(&as_text, &g.to_string()),
                    kit.state.is_effective_member(&id, &g, now),
                    "{id} in {g} at {now:?}"
                );
            }
        }
        for g in (11..=14u8).chain([20, 99]).map(group) {
            let from_state: Vec<String> = kit
                .state
                .expand_group(&g, now)
                .iter()
                .map(ToString::to_string)
                .collect();
            assert_eq!(
                directory.expand(&g.to_string()),
                from_state,
                "members of {g} at {now:?}"
            );
        }
    }
}

#[test]
fn a_running_directory_follows_the_log_and_keeps_the_feed() {
    let mut kit = setup();
    let mut directory = kit.state.directory(at(1_000), &names()).expect("directory");
    let first = directory.version();
    assert!(first >= 1);
    // The same state at the same time changes nothing.
    let same = kit
        .state
        .update_directory(&mut directory, at(1_000), &names())
        .expect("update");
    assert_eq!(same, first);
    // A person is put into a group: the version goes up and the feed names the group and its members.
    assert!(
        kit.step(
            1,
            1,
            Op::GroupMember {
                group: group(14),
                member: member(2),
                present: true
            }
        )
        .applied
    );
    let now: Stamp = at(1_000);
    let next = kit
        .state
        .update_directory(&mut directory, now, &names())
        .expect("update");
    assert!(next > first);
    let changes = directory.changes_since(first).expect("the feed holds it");
    assert!(changes.contains(&Change::MembersOf(group(14).to_string())));
    assert!(directory.is_member(&member(2).to_string(), &group(14).to_string()));
}
