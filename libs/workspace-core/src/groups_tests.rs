//! Groups: the tree and its kinds, members and what goes up, rights and what goes down, the rules
//! that only get stricter, offboarding, repairing a file, and the directory.

use azul_directory::{Change, Directory, GroupKind as DirKind, Role as DirRole};

use crate::{
    admin_model::{Id, Role, Workspace},
    group_policy::{Approval, Audit, PolicyField, PolicyPatch, Source},
    groups::{
        day_of, permission_rows, Closure, Group, GroupAction, GroupCtx, GroupKind, GroupRole, GroupState, Groups, Membership, EVERYONE_ID, GROUP_PERMISSIONS,
    },
    groups_directory::EVERYONE_NAME,
    groups_ops::{sample_with_groups, CrossDepartmentAdd, CROSS_DEPARTMENT_ADD},
    limits::Limits,
};

const TODAY: u32 = 20_000;
const DOMAIN: &str = "example.org";

fn addr(local: &str) -> String {
    format!("{local}@{DOMAIN}")
}

fn ctx<'a>(actor: &'a str, limits: &'a Limits) -> GroupCtx<'a> {
    GroupCtx { actor, today: TODAY, limits }
}

/// anna (owner), ben, clara, dora (members), emil (guest).
fn people() -> Workspace {
    let limits = Limits::default();
    let mut ws = Workspace::default();
    ws.add_domain(DOMAIN, &limits).unwrap();
    for (name, local, role) in [("Anna", "anna", Role::Owner), ("Ben", "ben", Role::Member), ("Clara", "clara", Role::Member), ("Dora", "dora", Role::Member), ("Emil", "emil", Role::Guest)] {
        ws.add_person(name, local, DOMAIN, role, &limits).unwrap();
    }
    ws
}

struct Tree {
    ws: Workspace,
    eng: Id,
    docs: Id,
    rel: Id,
    sales: Id,
    emea: Id,
}

/// Engineering (department) > Docs team (team) > Release 2.0 (project); Sales (department) > EMEA (team).
fn tree() -> Tree {
    let limits = Limits::default();
    let mut ws = people();
    let anna = addr("anna");
    let c = ctx(&anna, &limits);
    let eng = ws.create_group(&c, "Engineering", GroupKind::Department, None).unwrap().id;
    let docs = ws.create_group(&c, "Docs team", GroupKind::Team, Some(&eng)).unwrap().id;
    let rel = ws.create_group(&c, "Release 2.0", GroupKind::Project, Some(&docs)).unwrap().id;
    let sales = ws.create_group(&c, "Sales", GroupKind::Department, None).unwrap().id;
    let emea = ws.create_group(&c, "EMEA", GroupKind::Team, Some(&sales)).unwrap().id;
    Tree { ws, eng, docs, rel, sales, emea }
}

fn key<T: std::fmt::Debug>(outcome: Result<T, crate::words::Words>) -> String {
    outcome.unwrap_err().key
}

fn sorted(mut list: Vec<String>) -> Vec<String> {
    list.sort();
    list
}

// ---- the tree and its kinds ----

#[test]
fn a_new_workspace_has_the_group_everyone_and_nothing_else() {
    let ws = Workspace::default();
    assert_eq!(ws.groups.groups.len(), 1);
    let all = &ws.groups.groups[0];
    assert_eq!((all.id.as_str(), all.kind, all.name.as_str()), (EVERYONE_ID, GroupKind::Everyone, ""));
    assert!(ws.groups.memberships.is_empty());
}

#[test]
fn the_kind_table_says_what_sits_in_what() {
    use GroupKind::{Department, Everyone, Project, Team};
    let table = [
        (Department, Department, true),
        (Department, Team, false),
        (Department, Project, false),
        (Team, Department, true),
        (Team, Team, true),
        (Team, Project, false),
        (Project, Department, true),
        (Project, Team, true),
        (Project, Project, false),
    ];
    for (child, parent, fits) in table {
        assert_eq!(child.fits_in(parent), fits, "{child:?} in {parent:?}");
    }
    for parent in [Department, Team, Project, Everyone] {
        assert!(!Everyone.fits_in(parent));
        assert!(!parent.fits_in(Everyone));
    }
}

#[test]
fn a_group_goes_in_the_tree_where_its_kind_fits_and_not_elsewhere() {
    let mut t = tree();
    let limits = Limits::default();
    let anna = addr("anna");
    let c = ctx(&anna, &limits);
    assert_eq!(key(t.ws.create_group(&c, "Inside project", GroupKind::Team, Some(&t.rel))), "azworkspace-groups-parent-kind");
    assert_eq!(key(t.ws.create_group(&c, "Dept in team", GroupKind::Department, Some(&t.docs))), "azworkspace-groups-parent-kind");
    assert_eq!(key(t.ws.create_group(&c, "Another all", GroupKind::Everyone, None)), "azworkspace-groups-everyone-fixed");
    assert_eq!(key(t.ws.create_group(&c, "In all", GroupKind::Team, Some(EVERYONE_ID))), "azworkspace-groups-parent-kind");
    assert_eq!(key(t.ws.create_group(&c, "Lost", GroupKind::Team, Some("grp-nope"))), "azworkspace-model-unknown");
    assert!(t.ws.create_group(&c, "Platform", GroupKind::Department, Some(&t.eng)).is_ok());
    assert!(t.ws.create_group(&c, "Standalone team", GroupKind::Team, None).is_ok());
}

#[test]
fn a_name_is_not_empty_not_taken_by_a_sibling_and_cut_to_its_cap() {
    let mut t = tree();
    let limits = Limits::default();
    let anna = addr("anna");
    let c = ctx(&anna, &limits);
    assert_eq!(key(t.ws.create_group(&c, "   ", GroupKind::Team, None)), "azworkspace-groups-name-empty");
    assert_eq!(key(t.ws.create_group(&c, "engineering", GroupKind::Department, None)), "azworkspace-groups-name-taken");
    assert!(t.ws.create_group(&c, "Engineering", GroupKind::Team, Some(&t.sales)).is_ok(), "another parent, another list of names");
    let long = "x".repeat(limits.name_chars + 20);
    let added = t.ws.create_group(&c, &long, GroupKind::Team, None).unwrap();
    assert_eq!(t.ws.groups.get(&added.id).unwrap().name.chars().count(), limits.name_chars);
    assert_eq!(added.notes.len(), 1);
    assert_eq!(added.notes[0].key, "azworkspace-limit-name");
}

#[test]
fn the_tree_has_a_depth_cap_and_a_cap_on_groups_and_both_say_so() {
    let limits = Limits { group_depth: 3, groups: 7, ..Limits::default() };
    let mut ws = people();
    let anna = addr("anna");
    let c = ctx(&anna, &limits);
    let mut parent: Option<Id> = None;
    for level in 0..=3 {
        let made = ws.create_group(&c, &format!("level {level}"), GroupKind::Team, parent.as_deref()).unwrap();
        parent = Some(made.id);
    }
    let too_deep = ws.create_group(&c, "level 4", GroupKind::Team, parent.as_deref()).unwrap_err();
    assert_eq!((too_deep.key.as_str(), too_deep.get("max")), ("azworkspace-groups-limit-depth", Some("3")));
    for n in 0..2 {
        ws.create_group(&c, &format!("top {n}"), GroupKind::Team, None).unwrap();
    }
    let full = ws.create_group(&c, "one too many", GroupKind::Team, None).unwrap_err();
    assert_eq!((full.key.as_str(), full.get("max")), ("azworkspace-groups-limit-groups", Some("7")));
}

#[test]
fn moving_a_group_takes_what_is_in_it_along() {
    let mut t = tree();
    let limits = Limits::default();
    let anna = addr("anna");
    let c = ctx(&anna, &limits);
    t.ws.move_group(&c, &t.docs, Some(&t.sales)).unwrap();
    assert_eq!(t.ws.groups.get(&t.docs).unwrap().parent.as_deref(), Some(t.sales.as_str()));
    assert_eq!(t.ws.groups.path_from_top(&t.rel).iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["Sales", "Docs team", "Release 2.0"]);
    assert!(t.ws.move_group(&c, &t.docs, Some(&t.sales)).unwrap().is_empty(), "no change, no note");
    let rev = t.ws.groups.rev;
    t.ws.move_group(&c, &t.docs, Some(&t.sales)).unwrap();
    assert_eq!(t.ws.groups.rev, rev, "no change, no new revision");
}

#[test]
fn a_move_that_makes_a_loop_a_wrong_kind_a_taken_name_or_too_deep_is_refused() {
    let mut t = tree();
    let limits = Limits::default();
    let anna = addr("anna");
    let c = ctx(&anna, &limits);
    assert_eq!(key(t.ws.move_group(&c, &t.eng, Some(&t.rel))), "azworkspace-groups-cycle");
    assert_eq!(key(t.ws.move_group(&c, &t.eng, Some(&t.eng))), "azworkspace-groups-cycle");
    assert_eq!(key(t.ws.move_group(&c, &t.eng, Some(&t.docs))), "azworkspace-groups-cycle");
    assert_eq!(key(t.ws.move_group(&c, &t.eng, Some(&t.emea))), "azworkspace-groups-parent-kind");
    assert_eq!(key(t.ws.move_group(&c, &t.rel, Some(&t.rel))), "azworkspace-groups-cycle");
    t.ws.create_group(&c, "Docs team", GroupKind::Team, Some(&t.sales)).unwrap();
    assert_eq!(key(t.ws.move_group(&c, &t.docs, Some(&t.sales))), "azworkspace-groups-name-taken");
    assert_eq!(key(t.ws.move_group(&c, EVERYONE_ID, Some(&t.sales))), "azworkspace-groups-everyone-fixed");

    let tight = Limits { group_depth: 3, ..Limits::default() };
    let c = ctx(&anna, &tight);
    let mut ws = people();
    let a = ws.create_group(&c, "a", GroupKind::Team, None).unwrap().id;
    let b = ws.create_group(&c, "b", GroupKind::Team, Some(&a)).unwrap().id;
    ws.create_group(&c, "c", GroupKind::Team, Some(&b)).unwrap();
    let x = ws.create_group(&c, "x", GroupKind::Team, None).unwrap().id;
    let y = ws.create_group(&c, "y", GroupKind::Team, Some(&x)).unwrap().id;
    let z = ws.create_group(&c, "z", GroupKind::Team, Some(&y)).unwrap().id;
    assert_eq!(key(ws.move_group(&c, &b, Some(&z))), "azworkspace-groups-limit-depth");
    assert!(ws.move_group(&c, &b, Some(&y)).is_ok());
}

#[test]
fn a_group_is_archived_restored_and_deleted_only_when_empty() {
    let mut t = tree();
    let limits = Limits::default();
    let anna = addr("anna");
    let c = ctx(&anna, &limits);
    t.ws.set_group_state(&c, &t.rel, GroupState::Archived).unwrap();
    assert_eq!(key(t.ws.add_member(&c, &t.rel, &addr("clara"), GroupRole::Member, None)), "azworkspace-groups-archived");
    assert_eq!(key(t.ws.create_group(&c, "in archived", GroupKind::Team, Some(&t.rel))), "azworkspace-groups-archived");
    t.ws.set_group_state(&c, &t.rel, GroupState::Active).unwrap();
    assert!(t.ws.add_member(&c, &t.rel, &addr("clara"), GroupRole::Member, None).is_ok());
    assert_eq!(key(t.ws.delete_group(&c, &t.rel)), "azworkspace-groups-not-empty");
    assert_eq!(key(t.ws.delete_group(&c, &t.docs)), "azworkspace-groups-not-empty");
    t.ws.remove_member(&c, &t.rel, &addr("clara")).unwrap();
    t.ws.delete_group(&c, &t.rel).unwrap();
    assert!(t.ws.groups.get(&t.rel).is_none());
    assert_eq!(key(t.ws.set_group_state(&c, EVERYONE_ID, GroupState::Archived)), "azworkspace-groups-everyone-fixed");
    assert_eq!(key(t.ws.delete_group(&c, EVERYONE_ID)), "azworkspace-groups-everyone-fixed");
}

#[test]
fn only_a_project_ends_and_only_in_the_future_and_not_too_far() {
    let mut t = tree();
    let limits = Limits::default();
    let anna = addr("anna");
    let c = ctx(&anna, &limits);
    t.ws.set_project_end(&c, &t.rel, Some(TODAY + 30)).unwrap();
    assert_eq!(t.ws.groups.get(&t.rel).unwrap().ends_on, Some(TODAY + 30));
    t.ws.set_project_end(&c, &t.rel, None).unwrap();
    assert_eq!(t.ws.groups.get(&t.rel).unwrap().ends_on, None);
    assert_eq!(key(t.ws.set_project_end(&c, &t.docs, Some(TODAY + 30))), "azworkspace-groups-project-only");
    assert_eq!(key(t.ws.set_project_end(&c, &t.rel, Some(TODAY))), "azworkspace-groups-date-past");
    assert_eq!(key(t.ws.set_project_end(&c, &t.rel, Some(TODAY + 3651))), "azworkspace-groups-date-far");
}

// ---- members: what goes up ----

fn staffed() -> Tree {
    let mut t = tree();
    let limits = Limits::default();
    let anna = addr("anna");
    let c = ctx(&anna, &limits);
    t.ws.add_member(&c, &t.eng, &addr("anna"), GroupRole::Owner, None).unwrap();
    t.ws.add_member(&c, &t.docs, &addr("ben"), GroupRole::Admin, None).unwrap();
    t.ws.add_member(&c, &t.rel, &addr("clara"), GroupRole::Member, None).unwrap();
    t.ws.add_member(&c, &t.rel, &addr("emil"), GroupRole::Member, None).unwrap();
    t.ws.add_member(&c, &t.emea, &addr("dora"), GroupRole::Member, None).unwrap();
    t
}

#[test]
fn a_person_in_a_subgroup_is_in_the_groups_above_and_the_list_says_through_which() {
    let t = staffed();
    let direct: Vec<String> = t.ws.members_of(&t.eng, Closure::Direct, TODAY).into_iter().map(|m| m.person).collect();
    assert_eq!(direct, [addr("anna")]);
    let all = t.ws.members_of(&t.eng, Closure::Effective, TODAY);
    assert_eq!(sorted(all.iter().map(|m| m.person.clone()).collect()), [addr("anna"), addr("ben"), addr("clara"), addr("emil")]);
    let ben = all.iter().find(|m| m.person == addr("ben")).unwrap();
    assert_eq!((ben.role, ben.via.as_deref()), (GroupRole::Member, Some(t.docs.as_str())));
    let anna = all.iter().find(|m| m.person == addr("anna")).unwrap();
    assert_eq!((anna.role, anna.via.as_deref()), (GroupRole::Owner, None));
    let of_clara: Vec<String> = t.ws.groups_of(&addr("clara"), Closure::Effective, TODAY).into_iter().map(|g| g.group).collect();
    assert_eq!(sorted(of_clara), sorted(vec![t.rel.clone(), t.docs.clone(), t.eng.clone(), EVERYONE_ID.to_string()]));
    assert!(t.ws.is_member(&addr("clara"), &t.eng, TODAY));
    assert!(!t.ws.is_member(&addr("anna"), &t.docs, TODAY));
    assert!(!t.ws.is_member(&addr("dora"), &t.eng, TODAY));
}

#[test]
fn everyone_holds_every_person_who_is_not_a_guest_and_nobody_is_put_into_it() {
    let mut t = staffed();
    let limits = Limits::default();
    let anna = addr("anna");
    let c = ctx(&anna, &limits);
    let all: Vec<String> = t.ws.members_of(EVERYONE_ID, Closure::Direct, TODAY).into_iter().map(|m| m.person).collect();
    assert_eq!(sorted(all), [addr("anna"), addr("ben"), addr("clara"), addr("dora")]);
    assert_eq!(key(t.ws.add_member(&c, EVERYONE_ID, &addr("ben"), GroupRole::Member, None)), "azworkspace-groups-everyone-implied");
    assert!(t.ws.is_member(&addr("ben"), EVERYONE_ID, TODAY));
    assert!(!t.ws.is_member(&addr("emil"), EVERYONE_ID, TODAY));
}

#[test]
fn a_guest_is_only_in_projects() {
    let mut t = staffed();
    let limits = Limits::default();
    let anna = addr("anna");
    let c = ctx(&anna, &limits);
    assert_eq!(key(t.ws.add_member(&c, &t.docs, &addr("emil"), GroupRole::Member, None)), "azworkspace-groups-guest-only-projects");
    assert_eq!(key(t.ws.add_member(&c, &t.eng, &addr("emil"), GroupRole::Member, None)), "azworkspace-groups-guest-only-projects");
    assert!(t.ws.is_member(&addr("emil"), &t.rel, TODAY));
}

#[test]
fn a_membership_that_ends_counts_as_gone_from_its_last_day() {
    let mut t = staffed();
    let limits = Limits::default();
    let anna = addr("anna");
    let c = ctx(&anna, &limits);
    t.ws.add_member(&c, &t.docs, &addr("dora"), GroupRole::Member, Some(TODAY + 10)).unwrap();
    assert!(t.ws.is_member(&addr("dora"), &t.docs, TODAY + 9));
    assert!(!t.ws.is_member(&addr("dora"), &t.docs, TODAY + 10));
    assert!(t.ws.members_of(&t.docs, Closure::Direct, TODAY + 10).iter().all(|m| m.person != addr("dora")));
    assert_eq!(key(t.ws.add_member(&c, &t.docs, &addr("dora"), GroupRole::Member, Some(TODAY))), "azworkspace-groups-date-past");
    assert_eq!(key(t.ws.add_member(&c, &t.docs, &addr("dora"), GroupRole::Member, Some(TODAY + 3651))), "azworkspace-groups-date-far");
    t.ws.set_member_expiry(&c, &t.docs, &addr("dora"), None).unwrap();
    assert!(t.ws.is_member(&addr("dora"), &t.docs, TODAY + 5000));
    assert_eq!(key(t.ws.set_member_expiry(&c, &t.docs, &addr("clara"), None)), "azworkspace-groups-not-member");
}

#[test]
fn adding_twice_changes_the_role_and_keeps_one_row_and_the_first_adder() {
    let mut t = staffed();
    let limits = Limits::default();
    let ben = addr("ben");
    let anna = addr("anna");
    t.ws.add_member(&ctx(&anna, &limits), &t.docs, &addr("dora"), GroupRole::Member, None).unwrap();
    t.ws.add_member(&ctx(&ben, &limits), &t.docs, &addr("dora"), GroupRole::Member, Some(TODAY + 4)).unwrap();
    let rows: Vec<&Membership> = t.ws.groups.memberships.iter().filter(|m| m.group == t.docs && m.person == addr("dora")).collect();
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].added_by.as_str(), rows[0].expires_on), (anna.as_str(), Some(TODAY + 4)));
    t.ws.set_member_role(&ctx(&anna, &limits), &t.docs, &addr("dora"), GroupRole::Admin).unwrap();
    assert_eq!(t.ws.groups.membership(&t.docs, &addr("dora")).unwrap().role, GroupRole::Admin);
    assert_eq!(key(t.ws.set_member_role(&ctx(&anna, &limits), &t.docs, &addr("clara"), GroupRole::Admin)), "azworkspace-groups-not-member");
}

#[test]
fn a_group_has_at_most_so_many_admins_a_person_so_many_groups_and_the_workspace_so_many_memberships() {
    let limits = Limits { group_admins: 2, groups_per_person: 2, ..Limits::default() };
    let mut t = tree();
    let anna = addr("anna");
    let c = ctx(&anna, &limits);
    t.ws.add_member(&c, &t.eng, &addr("anna"), GroupRole::Owner, None).unwrap();
    t.ws.add_member(&c, &t.eng, &addr("ben"), GroupRole::Admin, None).unwrap();
    let admins = t.ws.add_member(&c, &t.eng, &addr("clara"), GroupRole::Admin, None).unwrap_err();
    assert_eq!((admins.key.as_str(), admins.get("max")), ("azworkspace-groups-limit-admins", Some("2")));
    t.ws.add_member(&c, &t.docs, &addr("clara"), GroupRole::Member, None).unwrap();
    t.ws.add_member(&c, &t.sales, &addr("clara"), GroupRole::Member, None).unwrap();
    assert_eq!(key(t.ws.add_member(&c, &t.emea, &addr("clara"), GroupRole::Member, None)), "azworkspace-groups-limit-person");

    let one_member = Limits { users: 1, ..Limits::default() };
    let mut t = tree();
    let c = ctx(&anna, &one_member);
    t.ws.add_member(&c, &t.docs, &addr("ben"), GroupRole::Member, None).unwrap();
    assert_eq!(key(t.ws.add_member(&c, &t.docs, &addr("clara"), GroupRole::Member, None)), "azworkspace-groups-limit-members");

    let total = Limits { memberships: 1, ..Limits::default() };
    let mut t = tree();
    let c = ctx(&anna, &total);
    t.ws.add_member(&c, &t.docs, &addr("ben"), GroupRole::Member, None).unwrap();
    assert_eq!(key(t.ws.add_member(&c, &t.emea, &addr("ben"), GroupRole::Member, None)), "azworkspace-groups-limit-total");
}

// ---- rights: what goes down ----

#[test]
fn an_admin_of_a_group_acts_on_it_and_below_and_nowhere_else() {
    let t = staffed();
    let limits = Limits::default();
    let ben = addr("ben");
    let c = ctx(&ben, &limits);
    for action in [GroupAction::AddMember, GroupAction::RemoveMember, GroupAction::RenameGroup, GroupAction::MoveGroup, GroupAction::CreateGroup, GroupAction::SetPolicy] {
        assert!(t.ws.can(&c, action, Some(&t.docs)).is_ok(), "{action:?} on the group");
        assert!(t.ws.can(&c, action, Some(&t.rel)).is_ok(), "{action:?} below");
        assert_eq!(key(t.ws.can(&c, action, Some(&t.eng))), "azworkspace-groups-not-allowed", "{action:?} above");
        assert_eq!(key(t.ws.can(&c, action, Some(&t.sales))), "azworkspace-groups-not-allowed", "{action:?} beside");
    }
    for action in [GroupAction::ArchiveGroup, GroupAction::DeleteGroup, GroupAction::SetMemberRole] {
        assert!(t.ws.can(&c, action, Some(&t.docs)).is_err(), "{action:?} needs an owner");
    }
    assert!(t.ws.can(&c, GroupAction::CreateGroup, None).is_err(), "the top level is for admins of the workspace");
    assert_eq!(
        t.ws.allowed_actions(&c, Some(&t.docs)),
        [GroupAction::CreateGroup, GroupAction::RenameGroup, GroupAction::MoveGroup, GroupAction::AddMember, GroupAction::RemoveMember, GroupAction::SetPolicy]
    );
}

#[test]
fn a_member_of_a_subgroup_gets_no_right_above_and_a_guest_gets_none_at_all() {
    let mut t = staffed();
    let limits = Limits::default();
    let anna = addr("anna");
    t.ws.add_member(&ctx(&anna, &limits), &t.rel, &addr("emil"), GroupRole::Owner, None).unwrap();
    let emil = addr("emil");
    assert!(t.ws.can(&ctx(&emil, &limits), GroupAction::AddMember, Some(&t.rel)).is_err(), "a guest never acts");
    let clara = addr("clara");
    assert!(t.ws.can(&ctx(&clara, &limits), GroupAction::AddMember, Some(&t.docs)).is_err());
    assert!(t.ws.can(&ctx(&clara, &limits), GroupAction::AddMember, Some(&t.eng)).is_err());
    assert_eq!(key(t.ws.can(&ctx("nobody@example.org", &limits), GroupAction::AddMember, Some(&t.eng))), "azworkspace-model-unknown");
}

#[test]
fn an_admin_or_owner_of_the_workspace_acts_everywhere() {
    let t = staffed();
    let limits = Limits::default();
    let anna = addr("anna");
    let c = ctx(&anna, &limits);
    for (action, _, _) in GROUP_PERMISSIONS.iter() {
        assert!(t.ws.can(&c, *action, Some(&t.emea)).is_ok());
        assert!(t.ws.can(&c, *action, None).is_ok());
    }
}

#[test]
fn only_an_owner_of_the_group_names_admins_and_takes_one_out() {
    let mut t = staffed();
    let limits = Limits::default();
    let ben = addr("ben");
    let anna = addr("anna");
    let c = ctx(&ben, &limits);
    assert!(t.ws.add_member(&c, &t.rel, &addr("dora"), GroupRole::Member, None).is_ok());
    assert_eq!(key(t.ws.add_member(&c, &t.rel, &addr("dora"), GroupRole::Admin, None)), "azworkspace-groups-not-allowed");
    t.ws.add_member(&ctx(&anna, &limits), &t.docs, &addr("clara"), GroupRole::Admin, None).unwrap();
    assert_eq!(key(t.ws.remove_member(&c, &t.docs, &addr("clara"))), "azworkspace-groups-not-allowed");
    t.ws.remove_member(&ctx(&anna, &limits), &t.docs, &addr("clara")).unwrap();
    assert_eq!(key(t.ws.remove_member(&ctx(&anna, &limits), &t.docs, &addr("clara"))), "azworkspace-groups-not-member");
}

#[test]
fn the_permission_table_has_a_row_for_every_action_and_the_rule_is_one_constant() {
    let rows = permission_rows();
    assert_eq!(rows.len(), GROUP_PERMISSIONS.len());
    assert_eq!(rows.len(), 9);
    assert!(rows.iter().all(|r| r.label.key.starts_with("azworkspace-groups-act-")));
    let delete = GROUP_PERMISSIONS.iter().find(|(a, _, _)| *a == GroupAction::DeleteGroup).unwrap();
    assert_eq!((delete.1, delete.2), (GroupRole::Owner, Role::Admin));
    assert_eq!(CROSS_DEPARTMENT_ADD, CrossDepartmentAdd::OnlyForDepartments);
}

#[test]
fn a_group_admin_adds_anyone_to_a_team_but_not_a_person_of_another_part_to_a_department() {
    let mut t = staffed();
    let limits = Limits::default();
    let anna = addr("anna");
    let ben = addr("ben");
    t.ws.add_member(&ctx(&anna, &limits), &t.eng, &ben, GroupRole::Admin, None).unwrap();
    let platform = t.ws.create_group(&ctx(&anna, &limits), "Platform", GroupKind::Department, Some(&t.eng)).unwrap().id;
    let c = ctx(&ben, &limits);
    // dora is in the part of Sales only
    assert_eq!(key(t.ws.add_member(&c, &platform, &addr("dora"), GroupRole::Member, None)), "azworkspace-groups-other-part");
    // a team takes any person
    assert!(t.ws.add_member(&c, &t.docs, &addr("dora"), GroupRole::Member, None).is_ok());
    // now dora is in a group of this part, and clara was already
    assert!(t.ws.add_member(&c, &platform, &addr("dora"), GroupRole::Member, None).is_ok());
    assert!(t.ws.add_member(&c, &platform, &addr("clara"), GroupRole::Member, None).is_ok());
}

#[test]
fn an_admin_of_the_whole_workspace_has_no_part_to_keep_to() {
    let mut t = staffed();
    let limits = Limits::default();
    let anna = addr("anna");
    let platform = t.ws.create_group(&ctx(&anna, &limits), "Platform", GroupKind::Department, Some(&t.eng)).unwrap().id;
    assert!(t.ws.add_member(&ctx(&anna, &limits), &platform, &addr("dora"), GroupRole::Member, None).is_ok());
}

// ---- rules that only get stricter ----

fn patch_devices(n: u8) -> PolicyPatch {
    PolicyPatch { max_devices: Some(n), ..PolicyPatch::default() }
}

#[test]
fn a_group_makes_a_rule_stricter_and_never_looser() {
    let mut t = tree();
    let limits = Limits::default();
    let anna = addr("anna");
    let c = ctx(&anna, &limits);
    assert!(t.ws.set_group_policy(&c, &t.eng, patch_devices(5)).unwrap().is_empty());
    assert_eq!(key(t.ws.set_group_policy(&c, &t.docs, patch_devices(6))), "azworkspace-groups-policy-loosens");
    assert!(t.ws.set_group_policy(&c, &t.docs, patch_devices(4)).is_ok());
    let looser_hours = PolicyPatch { credential_hours: Some(24), ..PolicyPatch::default() };
    assert_eq!(key(t.ws.set_group_policy(&c, &t.eng, looser_hours.clone())), "azworkspace-groups-policy-loosens");
    assert_eq!(t.ws.loosening_fields(&t.eng, &looser_hours), [PolicyField::CredentialHours]);
    let mixed = PolicyPatch { browser_devices: Some(true), passkey_recovery: Some(true), audit: Some(Audit::None), device_approval: Some(Approval::SelfOrQuorum), ..PolicyPatch::default() };
    assert_eq!(t.ws.loosening_fields(&t.eng, &mixed), [PolicyField::PasskeyRecovery, PolicyField::Audit], "the same value as above is not looser");
    let stricter = PolicyPatch { sso_required: Some(true), passkey_recovery: Some(false), audit: Some(Audit::AccessFull), device_approval: Some(Approval::SelfOnly), browser_devices: Some(false), ..PolicyPatch::default() };
    assert!(t.ws.set_group_policy(&c, &t.sales, stricter).unwrap().is_empty());
    assert_eq!(key(t.ws.set_group_policy(&c, EVERYONE_ID, patch_devices(1))), "azworkspace-groups-everyone-fixed");
}

#[test]
fn a_value_out_of_range_is_refused_with_the_range() {
    let mut t = tree();
    let limits = Limits::default();
    let anna = addr("anna");
    let c = ctx(&anna, &limits);
    for n in [0u8, 65] {
        let words = t.ws.set_group_policy(&c, &t.eng, patch_devices(n)).unwrap_err();
        assert_eq!((words.key.as_str(), words.get("min"), words.get("max")), ("azworkspace-groups-policy-range", Some("1"), Some("64")));
    }
    let hours = PolicyPatch { credential_hours: Some(0), ..PolicyPatch::default() };
    assert_eq!(key(t.ws.set_group_policy(&c, &t.eng, hours)), "azworkspace-groups-policy-range");
}

#[test]
fn a_looser_value_below_reads_as_held_back_when_a_group_above_gets_stricter() {
    let mut t = tree();
    let limits = Limits::default();
    let anna = addr("anna");
    let c = ctx(&anna, &limits);
    t.ws.set_group_policy(&c, &t.docs, patch_devices(8)).unwrap();
    let notes = t.ws.set_group_policy(&c, &t.eng, patch_devices(5)).unwrap();
    assert_eq!(notes.len(), 1);
    assert_eq!((notes[0].key.as_str(), notes[0].get("name")), ("azworkspace-groups-policy-held", Some("Docs team")));
    let docs = t.ws.groups.effective_policy(&t.docs).unwrap();
    assert_eq!(docs.policy.max_devices, 5);
    let row = docs.rows.iter().find(|r| r.field == PolicyField::MaxDevices).unwrap();
    assert_eq!((&row.source, row.set_here, row.held_back), (&Source::Group(t.eng.clone()), true, true));
    assert_eq!(row.value.key, "azworkspace-groups-value-devices");
    assert_eq!(row.value.get("count"), Some("5"));
    let other = docs.rows.iter().find(|r| r.field == PolicyField::Audit).unwrap();
    assert_eq!((&other.source, other.set_here, other.held_back), (&Source::Workspace, false, false));
    t.ws.set_group_policy(&c, &t.eng, PolicyPatch::default()).unwrap();
    assert_eq!(t.ws.groups.effective_policy(&t.docs).unwrap().policy.max_devices, 8);
    assert!(!t.ws.groups.effective_policy(&t.docs).unwrap().rows.iter().any(|r| r.held_back));
}

#[test]
fn a_person_in_several_groups_gets_the_strictest_of_them() {
    let mut t = staffed();
    let limits = Limits::default();
    let anna = addr("anna");
    let c = ctx(&anna, &limits);
    t.ws.add_member(&c, &t.docs, &addr("dora"), GroupRole::Member, None).unwrap();
    t.ws.set_group_policy(&c, &t.docs, patch_devices(6)).unwrap();
    t.ws.set_group_policy(&c, &t.emea, PolicyPatch { sso_required: Some(true), browser_devices: Some(false), ..PolicyPatch::default() }).unwrap();
    let dora = t.ws.policy_of_person(&addr("dora"), TODAY);
    assert_eq!((dora.max_devices, dora.sso_required, dora.browser_devices), (6, true, false));
    let ben = t.ws.policy_of_person(&addr("ben"), TODAY);
    assert_eq!((ben.max_devices, ben.sso_required, ben.browser_devices), (6, false, true));
    let none = t.ws.policy_of_person("nobody@example.org", TODAY);
    assert_eq!(none, t.ws.groups.account_policy);
}

#[test]
fn a_move_that_loosens_the_rules_of_a_group_below_is_for_admins_of_the_workspace_only() {
    let mut t = staffed();
    let limits = Limits::default();
    let anna = addr("anna");
    let ben = addr("ben");
    t.ws.add_member(&ctx(&anna, &limits), &t.eng, &ben, GroupRole::Admin, None).unwrap();
    t.ws.add_member(&ctx(&anna, &limits), &t.sales, &ben, GroupRole::Admin, None).unwrap();
    t.ws.set_group_policy(&ctx(&anna, &limits), &t.eng, patch_devices(5)).unwrap();
    assert_eq!(key(t.ws.move_group(&ctx(&ben, &limits), &t.docs, Some(&t.sales))), "azworkspace-groups-move-loosens");
    assert_eq!(t.ws.groups.get(&t.docs).unwrap().parent.as_deref(), Some(t.eng.as_str()));
    let notes = t.ws.move_group(&ctx(&anna, &limits), &t.docs, Some(&t.sales)).unwrap();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].key, "azworkspace-groups-move-loosened");
    assert_eq!(t.ws.groups.effective_policy(&t.docs).unwrap().policy.max_devices, 10);
    assert!(t.ws.move_group(&ctx(&ben, &limits), &t.docs, Some(&t.eng)).unwrap().is_empty(), "stricter is fine");
}

#[test]
fn the_move_sheet_can_ask_what_a_move_would_loosen_before_it_is_made() {
    let mut t = staffed();
    let limits = Limits::default();
    let anna = addr("anna");
    t.ws.set_group_policy(&ctx(&anna, &limits), &t.eng, patch_devices(5)).unwrap();
    let before = t.ws.clone();
    // Docs and the project below it both lose the stricter limit of Engineering.
    assert_eq!(
        t.ws.loosened_by_move(&t.docs, Some(&t.sales)),
        [(t.docs.clone(), PolicyField::MaxDevices), (t.rel.clone(), PolicyField::MaxDevices)]
    );
    assert!(t.ws.loosened_by_move(&t.docs, Some(&t.eng)).is_empty(), "where it is, nothing changes");
    assert!(t.ws.loosened_by_move("no-such-group", Some(&t.sales)).is_empty());
    assert_eq!(t.ws, before, "asking changes nothing");
    let notes = t.ws.move_group(&ctx(&anna, &limits), &t.docs, Some(&t.sales)).unwrap();
    assert_eq!(notes[0].key, "azworkspace-groups-move-loosened");
    assert_eq!(notes[0].args, [("count".to_string(), "2".to_string())], "the note counts what the preview lists");
}

#[test]
fn stricter_of_two_is_the_strictest_in_every_field() {
    let a = crate::group_policy::Policy::business();
    let mut b = a.clone();
    b.max_devices = 3;
    b.credential_hours = 6;
    b.sso_required = true;
    b.passkey_recovery = true;
    b.audit = Audit::AccessFull;
    b.browser_devices = false;
    b.device_approval = Approval::SelfOnly;
    let both = a.stricter_of(&b);
    assert_eq!((both.max_devices, both.credential_hours, both.sso_required, both.audit, both.browser_devices, both.device_approval), (3, 6, true, Audit::AccessFull, false, Approval::SelfOnly));
    assert!(!both.passkey_recovery, "off is the stricter value");
    assert_eq!(both, b.stricter_of(&a));
}

// ---- offboarding ----

#[test]
fn the_offboarding_plan_lists_the_groups_left_the_handover_and_the_keys_that_change() {
    let mut t = staffed();
    let limits = Limits::default();
    let anna = addr("anna");
    let c = ctx(&anna, &limits);
    t.ws.add_member(&c, &t.sales, &addr("dora"), GroupRole::Owner, None).unwrap();
    let plan = t.ws.offboard_plan(&addr("dora"), TODAY).unwrap();
    assert_eq!(sorted(plan.left.clone()), sorted(vec![t.sales.clone(), t.emea.clone()]));
    assert_eq!(plan.handed_over, [(t.sales.clone(), None)]);
    assert_eq!(sorted(plan.rekey.clone()), sorted(vec![t.sales.clone(), t.emea.clone(), EVERYONE_ID.to_string()]));
    let keys: Vec<&str> = plan.steps.iter().map(|s| s.key.as_str()).collect();
    assert_eq!(
        keys,
        [
            "azworkspace-groups-offboard-stop",
            "azworkspace-groups-offboard-leave",
            "azworkspace-groups-offboard-handover",
            "azworkspace-groups-offboard-rekey",
            "azworkspace-groups-offboard-keep"
        ]
    );
    assert_eq!(plan.steps[1].get("count"), Some("2"));
    assert_eq!(plan.steps[3].get("count"), Some("3"));
}

#[test]
fn a_group_goes_to_an_owner_of_a_group_above_when_the_leaver_was_its_only_owner() {
    let mut t = staffed();
    let limits = Limits::default();
    let anna = addr("anna");
    let c = ctx(&anna, &limits);
    t.ws.add_member(&c, &t.sales, &addr("anna"), GroupRole::Owner, None).unwrap();
    t.ws.add_member(&c, &t.emea, &addr("dora"), GroupRole::Owner, None).unwrap();
    let plan = t.ws.offboard_plan(&addr("dora"), TODAY).unwrap();
    assert_eq!(plan.handed_over, [(t.emea.clone(), Some(addr("anna")))]);
    let done = t.ws.offboard_person(&c, &addr("dora")).unwrap();
    assert_eq!(done, plan);
    assert!(t.ws.person(&addr("dora")).is_none());
    assert!(t.ws.groups.memberships.iter().all(|m| m.person != addr("dora")));
    assert_eq!(t.ws.groups.membership(&t.emea, &addr("anna")).unwrap().role, GroupRole::Owner);
}

#[test]
fn offboarding_the_last_owner_or_by_a_person_without_the_right_changes_nothing() {
    let mut t = staffed();
    let limits = Limits::default();
    let anna = addr("anna");
    let before = t.ws.clone();
    assert_eq!(key(t.ws.offboard_person(&ctx(&anna, &limits), &anna)), "azworkspace-model-last-owner");
    assert_eq!(t.ws, before);
    let ben = addr("ben");
    assert_eq!(key(t.ws.offboard_person(&ctx(&ben, &limits), &addr("dora"))), "azworkspace-groups-not-allowed");
    assert_eq!(t.ws, before);
    assert_eq!(key(t.ws.offboard_plan("nobody@example.org", TODAY)), "azworkspace-model-unknown");
}

// ---- repairing a file ----

#[test]
fn an_old_file_without_groups_loads_with_everyone_only() {
    let mut value = serde_json::to_value(Workspace::default()).unwrap();
    value.as_object_mut().unwrap().remove("groups");
    let ws: Workspace = serde_json::from_value(value).unwrap();
    assert_eq!(ws.groups, Groups::default());
}

#[test]
fn the_sample_with_groups_survives_a_round_trip_and_holds_no_secret() {
    let ws = sample_with_groups();
    let text = serde_json::to_string(&ws).unwrap();
    let back: Workspace = serde_json::from_str(&text).unwrap();
    assert_eq!(back, ws);
    for word in ["PRIVATE KEY", "password", "secret"] {
        assert!(!text.contains(word), "{word} in the saved model");
    }
    assert!(ws.groups.groups.len() >= 7);
    assert_eq!(ws.people.len(), 5);
}

#[test]
fn repairing_drops_what_cannot_hold_and_says_so() {
    let limits = Limits::default();
    let mut ws = people();
    let team = |id: &str, parent: Option<&str>| Group { id: id.to_string(), parent: parent.map(str::to_string), name: id.to_string(), kind: GroupKind::Team, state: GroupState::Active, ends_on: None, policy: PolicyPatch::default() };
    let member = |group: &str, person: &str| Membership { group: group.to_string(), person: person.to_string(), role: GroupRole::Member, added_by: String::new(), added_on: 1, expires_on: None };
    ws.groups = Groups {
        groups: vec![
            team("a", Some("b")),
            team("b", Some("a")),
            team("lost", Some("gone")),
            team("a", None),
            Group { id: "e2".to_string(), kind: GroupKind::Everyone, ..team("e2", None) },
            Group { id: "e3".to_string(), kind: GroupKind::Everyone, ..team("e3", None) },
        ],
        memberships: vec![member("a", &addr("ben")), member("a", &addr("ben")), member("a", "nobody@example.org"), member("nowhere", &addr("ben")), member(EVERYONE_ID, &addr("ben")), member("lost", &addr("clara"))],
        counter: 9,
        rev: 4,
        account_policy: crate::group_policy::Policy::business(),
        guest_membership_goes_up: true,
    };
    let notes = ws.heal_groups(&limits);
    let keys: Vec<&str> = notes.iter().map(|n| n.key.as_str()).collect();
    assert_eq!(keys, ["azworkspace-groups-heal-everyone", "azworkspace-groups-heal-duplicate", "azworkspace-groups-heal-parent", "azworkspace-groups-heal-members"]);
    assert_eq!(ws.groups.groups.iter().filter(|g| g.kind == GroupKind::Everyone).count(), 1);
    assert_eq!(ws.groups.get(EVERYONE_ID).unwrap().kind, GroupKind::Everyone);
    assert!(ws.groups.groups.iter().all(|g| ws.groups.depth_of(&g.id).is_some()), "no loop is left");
    assert_eq!(ws.groups.get("lost").unwrap().parent, None);
    assert_eq!(sorted(ws.groups.memberships.iter().map(|m| format!("{}:{}", m.group, m.person)).collect()), [format!("a:{}", addr("ben")), format!("lost:{}", addr("clara"))]);
    assert_eq!(ws.groups.rev, 5);
    assert!(ws.heal_groups(&limits).is_empty(), "a repaired file needs no more repair");
}

#[test]
fn repairing_keeps_what_fits_under_the_caps() {
    let mut ws = people();
    let team = |n: usize| Group { id: format!("grp-{n}"), parent: None, name: format!("team {n}"), kind: GroupKind::Team, state: GroupState::Active, ends_on: None, policy: PolicyPatch::default() };
    ws.groups.groups.extend((1..=6).map(team));
    let tight = Limits { groups: 4, ..Limits::default() };
    let notes = ws.heal_groups(&tight);
    assert_eq!(ws.groups.groups.len(), 4);
    assert_eq!(notes.len(), 1);
    assert_eq!((notes[0].key.as_str(), notes[0].get("count"), notes[0].get("max")), ("azworkspace-groups-heal-cap", Some("3"), Some("4")));
}

#[test]
fn a_loaded_file_is_repaired_and_the_first_repair_is_told() {
    let dir = azul_storage::testing::TempDir::new("groups-load");
    let limits = Limits::default();
    let mut ws = people();
    ws.groups.memberships.push(Membership { group: "grp-gone".to_string(), person: addr("ben"), role: GroupRole::Member, added_by: String::new(), added_on: 1, expires_on: None });
    crate::admin_model::save(dir.path(), &ws, &limits).unwrap();
    let loaded = crate::admin_model::load(dir.path(), &limits).unwrap();
    assert_eq!(loaded.notice.map(|n| n.key), Some("azworkspace-groups-heal-members".to_string()));
    assert!(loaded.workspace.groups.memberships.is_empty());
}

// ---- the directory ----

#[test]
fn the_directory_has_the_people_with_their_roles_and_the_groups_with_their_kinds() {
    let t = staffed();
    let limits = Limits::default();
    let anna = addr("anna");
    let mut ws = t.ws.clone();
    ws.add_member(&ctx(&anna, &limits), &t.emea, &addr("dora"), GroupRole::Admin, None).unwrap();
    let directory = ws.directory(TODAY).unwrap();
    let role = |local: &str| directory.member(&addr(local)).unwrap().role;
    assert_eq!((role("anna"), role("ben"), role("dora"), role("emil")), (DirRole::Owner, DirRole::GroupAdmin, DirRole::GroupAdmin, DirRole::Guest));
    assert_eq!(role("clara"), DirRole::Member);
    let ben = directory.member(&addr("ben")).unwrap();
    assert_eq!((ben.display_name.as_str(), ben.managed, ben.devices.len(), ben.active), ("Ben", None, 0, true));
    let all = directory.group(EVERYONE_ID).unwrap();
    assert_eq!((all.kind, all.name.as_str()), (DirKind::Everyone, EVERYONE_NAME));
    assert_eq!(directory.group(&t.rel).unwrap().kind, DirKind::Project);
    assert_eq!(directory.group(&t.rel).unwrap().parent.as_deref(), Some(t.docs.as_str()));
}

#[test]
fn expanding_a_group_in_the_directory_gives_the_effective_members_of_the_model() {
    let t = staffed();
    let directory = t.ws.directory(TODAY).unwrap();
    for group in &t.ws.groups.groups {
        let from_model = sorted(t.ws.members_of(&group.id, Closure::Effective, TODAY).into_iter().map(|m| m.person).collect());
        assert_eq!(directory.expand(&group.id), from_model, "group {}", group.name);
    }
    assert!(directory.is_member(&addr("clara"), &t.eng));
    assert_eq!(
        sorted(directory.groups_of(&addr("clara"))),
        sorted(t.ws.groups_of(&addr("clara"), Closure::Effective, TODAY).into_iter().map(|g| g.group).collect())
    );
}

#[test]
fn a_membership_that_ended_is_not_in_the_directory_of_that_day() {
    let mut t = staffed();
    let limits = Limits::default();
    let anna = addr("anna");
    t.ws.add_member(&ctx(&anna, &limits), &t.docs, &addr("dora"), GroupRole::Member, Some(TODAY + 3)).unwrap();
    assert!(t.ws.directory(TODAY + 2).unwrap().is_member(&addr("dora"), &t.docs));
    assert!(!t.ws.directory(TODAY + 3).unwrap().is_member(&addr("dora"), &t.docs));
}

#[test]
fn a_kept_directory_goes_up_one_version_and_names_what_changed() {
    let mut t = staffed();
    let limits = Limits::default();
    let anna = addr("anna");
    let mut kept = t.ws.directory(TODAY).unwrap();
    let before = kept.version();
    assert_eq!(t.ws.refresh_directory(TODAY, &mut kept).unwrap(), before, "nothing changed, same version");
    t.ws.add_member(&ctx(&anna, &limits), &t.docs, &addr("dora"), GroupRole::Member, None).unwrap();
    let after = t.ws.refresh_directory(TODAY, &mut kept).unwrap();
    assert_eq!(after, before + 1);
    let changes = kept.changes_since(before).unwrap();
    assert!(changes.contains(&Change::MembersOf(t.docs.clone())));
    assert!(changes.contains(&Change::MembersOf(t.eng.clone())));
    assert!(!changes.contains(&Change::MembersOf(t.sales.clone())));
    assert!(t.ws.directory_matches(TODAY, &kept));
}

#[test]
fn the_sample_directory_reads_like_the_sample_model() {
    let ws = sample_with_groups();
    let today = day_of(1_800_000_000);
    let directory = ws.directory(today).unwrap();
    assert_eq!(directory.members().len(), 5);
    assert_eq!(directory.groups().len(), ws.groups.groups.len());
}

#[test]
fn every_kind_state_and_role_has_a_label_and_they_differ() {
    let kinds = [GroupKind::Team, GroupKind::Department, GroupKind::Project, GroupKind::Everyone].map(|k| k.label().key);
    let states = [GroupState::Active, GroupState::Archived].map(|s| s.label().key);
    let roles = [GroupRole::Member, GroupRole::Admin, GroupRole::Owner].map(|r| r.label().key);
    for set in [kinds.to_vec(), states.to_vec(), roles.to_vec()] {
        let mut sorted_set = set.clone();
        sorted_set.sort();
        sorted_set.dedup();
        assert_eq!(sorted_set.len(), set.len());
        assert!(set.iter().all(|k| k.starts_with("azworkspace-groups-")));
    }
}
