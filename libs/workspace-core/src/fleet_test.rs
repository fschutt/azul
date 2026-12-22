use super::*;
use crate::{fleet_fake::FakeFleet, limits::Limits};

fn ctx(limits: &Limits) -> PagesCtx<'_> {
    PagesCtx { actor: "account:me", today: 1, limits }
}

#[test]
fn an_import_makes_the_servers_and_their_network_in_an_empty_workspace() {
    let limits = Limits::default();
    let mut workspace = Workspace::made_by("me");
    let taken = FakeFleet::new().import("/old/home").unwrap();
    assert_eq!(workspace.take_over(&ctx(&limits), None, &taken, 9).unwrap(), (2, 1));
    let network = workspace.networks_of_kind(NetworkKind::Pages)[0].clone();
    assert_eq!((network.name.as_str(), workspace.network_proxies(&network.id)), ("mesh", vec!["vps1".to_string(), "vps2".to_string()]));
    let server = &workspace.servers[0];
    assert_eq!((server.host.as_str(), server.user.as_str(), server.host_key.as_deref()), ("203.0.113.10", "root", Some("SHA256:sample")));
    assert_eq!(workspace.reach_of(&server.id).unwrap().key, "/home/me/.ssh/id_ed25519");
    // the same folder again adds nothing twice
    workspace.take_over(&ctx(&limits), None, &taken, 10).unwrap();
    assert_eq!((workspace.servers.len(), workspace.networks.list.len()), (2, 1));
}

#[test]
fn a_server_that_was_looked_at_keeps_its_place_and_joins_the_network_it_is_in() {
    let limits = Limits::default();
    let mut workspace = Workspace::made_by("me");
    let id = workspace.add_server(NewServer { name: "mine".to_string(), host: "203.0.113.10".to_string(), port: 22, user: "root".to_string(), roles: vec![ServerRole::Mail] }, &limits).unwrap().id;
    let reach = Reach { server: id.clone(), login: "root@203.0.113.10".to_string(), ssh_port: 22, key: "store:x".to_string(), host_key: "SHA256:a".to_string(), name: "mine".to_string() };
    let taken = FakeFleet::new().adopt(&reach).unwrap();
    workspace.take_over(&ctx(&limits), Some(&id), &taken, 9).unwrap();
    assert_eq!(workspace.servers.len(), 1);
    assert_eq!(workspace.program_record(&id, Program::Azproxy).unwrap().name, "vps1");
    let network = workspace.networks_of_kind(NetworkKind::Pages)[0];
    assert_eq!(network.members, [id]);
}

#[test]
fn a_release_that_failed_is_not_taken_again_by_itself() {
    let limits = Limits::default();
    let mut workspace = Workspace::made_by("me");
    let id = workspace.add_network(&ctx(&limits), "mesh", NetworkKind::Pages).unwrap().id;
    let (third, fourth) = (Newest { version: "0.3.0".to_string(), serial: "3".to_string(), needs_newer: false, workspace: None }, Newest { version: "0.4.0".to_string(), serial: "4".to_string(), needs_newer: false, workspace: None });
    let rule = |w: &Workspace| w.network(&id).unwrap().updates.clone();
    assert!(!rule(&workspace).takes(&third));
    workspace.set_auto_update(&ctx(&limits), &id, true).unwrap();
    assert!(rule(&workspace).takes(&third));
    workspace.hold_release(&id, Some("3"));
    assert!(!rule(&workspace).takes(&third) && rule(&workspace).takes(&fourth));
    workspace.set_auto_update(&ctx(&limits), &id, true).unwrap();
    assert!(rule(&workspace).takes(&third));
}

#[test]
fn versions_are_compared_by_their_numbers() {
    for (there, here, is) in [("0.10.0", "0.9.1", true), ("0.3.0", "0.3.0", false), ("0.3.0+gabc", "0.3.0", false), ("0.2.9", "0.3.0", false), ("1.0", "0.9.9.9", true), ("x", "0.1.0", false)] {
        assert_eq!(newer(there, here), is, "{there} {here}");
    }
}

/// Both answers of the stand-in come from one look at its state (it took its own lock twice here and waited for itself).
#[test]
fn the_newest_release_of_the_stand_in_is_answered() {
    use crate::fleet_fake::{FakeFleet, NEWEST};
    assert_eq!(FakeFleet::new().newest().map(|newest| (newest.version, newest.needs_newer, newest.workspace)), Ok((NEWEST.to_string(), false, None)));
    assert_eq!(FakeFleet::new().needing_newer().newest().map(|newest| (newest.needs_newer, newest.workspace)), Ok((true, Some("9.0.0".to_string()))));
    assert!(matches!(FakeFleet::new().without_release().newest(), Err(FleetError::NoRelease)));
}

#[test]
fn a_server_that_answered_the_look_at_its_programs_is_one_that_was_heard_from() {
    let limits = Limits::default();
    let mut workspace = Workspace::made_by("me");
    workspace.take_over(&ctx(&limits), None, &FakeFleet::new().import("/old/home").unwrap(), 9).unwrap();
    assert!(workspace.servers[0].checks.is_empty());
    workspace.note_answer("vps1", true, 20);
    workspace.note_answer("vps2", false, 20);
    workspace.note_answer("nobody", false, 20);
    assert_eq!(workspace.servers.iter().map(|s| (s.checks[0].level, s.checked_at)).collect::<Vec<_>>(), [(Level::Ok, 20), (Level::Fail, 20)]);
    // a real check says more, and stays
    workspace.servers[0].checks = vec![Check::new("disk", Level::Warn, Words::new("azworkspace-x"))];
    workspace.note_answer("vps1", true, 30);
    assert_eq!((workspace.servers[0].checks[0].id.as_str(), workspace.servers[0].checked_at), ("disk", 20));
}
