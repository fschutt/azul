use super::*;
use crate::limits::Limits;

const NOW: u64 = 1_800_000_000;

/// Anna and Ben are owners who are in, Carla is an owner who has not come, and Dora is a member.
fn workspace() -> (Workspace, [String; 4]) {
    let mut workspace = Workspace::default();
    let ids = [("Anna", Role::Owner, Some("a1")), ("Ben", Role::Owner, Some("b2")), ("Carla", Role::Owner, None), ("Dora", Role::Member, Some("d4"))].map(|(name, role, member)| {
        let id = workspace.add_person(name, role, &Limits::default()).unwrap().id;
        let one = workspace.people.last_mut().unwrap();
        (one.member, one.account) = (member.map(str::to_string), member.map(|member| format!("key-{member}")));
        id
    });
    (workspace, ids)
}

#[test]
fn an_owner_is_asked_first_and_goes_two_days_later() {
    let (mut workspace, [anna, ben, carla, dora]) = workspace();
    assert_eq!(workspace.leaving(&ben, &anna, NOW), Leaving::NotAsked);
    for (person, why) in [(&anna, "the person himself"), (&carla, "nobody came in as Carla"), (&dora, "no owner")] {
        assert_eq!(workspace.leaving(person, &anna, NOW), Leaving::AtOnce, "{why}");
    }
    workspace.ask_to_leave(&ben, NOW).unwrap();
    workspace.ask_to_leave(&ben, NOW + 500).unwrap();
    assert_eq!(workspace.leaving(&ben, &anna, NOW + 500), Leaving::From(NOW + OWNER_WAIT_SECS), "the first time holds");
    assert_eq!(workspace.leaving(&ben, &anna, NOW + OWNER_WAIT_SECS), Leaving::AtOnce);
    workspace.let_stay(&ben).unwrap();
    assert_eq!(workspace.leaving(&ben, &anna, NOW + OWNER_WAIT_SECS), Leaving::NotAsked);
}

#[test]
fn who_can_go_at_once_is_not_asked() {
    let (mut workspace, [_, _, carla, dora]) = workspace();
    for person in [&carla, &dora] {
        assert_eq!(workspace.ask_to_leave(person, NOW).unwrap_err().key, "azworkspace-owner-no-wait");
        assert_eq!(workspace.let_stay(person).unwrap_err().key, "azworkspace-owner-no-wait");
    }
    assert_eq!(workspace.ask_to_leave("person-99", NOW).unwrap_err().key, "azworkspace-model-unknown");
}

#[test]
fn a_lower_role_ends_the_wait() {
    let (mut workspace, [_, ben, ..]) = workspace();
    workspace.ask_to_leave(&ben, NOW).unwrap();
    workspace.set_role(&ben, Role::Member).unwrap();
    assert_eq!(workspace.person(&ben).unwrap().leaves_at, None);
}

#[test]
fn a_workspace_with_the_wrong_name_gets_the_right_owner() {
    let (mut workspace, [anna, _, _, dora]) = workspace();
    workspace.hand_over(&anna, &dora, NOW).unwrap();
    assert_eq!((workspace.person(&dora).unwrap().role, workspace.person(&anna).unwrap().leaves_at), (Role::Owner, Some(NOW + OWNER_WAIT_SECS)));
    let before = workspace.clone();
    assert!(workspace.hand_over(&anna, &anna, NOW).is_err() && workspace.hand_over(&anna, "person-99", NOW).is_err());
    assert_eq!(workspace, before, "a refusal changes nothing");
}
