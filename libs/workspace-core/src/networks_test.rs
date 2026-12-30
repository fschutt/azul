use super::*;
use crate::{
    admin_model::{sample, NewServer},
    installs::Installed,
    installs_fake::sample_reach,
    pages::PageMode,
};

const ANNA: &str = "anna@example.org";
const BEN: &str = "ben@example.org";
const TODAY: u32 = 20_833;

fn ctx<'a>(actor: &'a str, limits: &'a Limits) -> PagesCtx<'a> {
    PagesCtx { actor, today: TODAY, limits }
}

/// Puts the program on the server: the host key is confirmed, the install is planned and noted.
pub(crate) fn install(ws: &mut Workspace, id: &str, program: Program) {
    let limits = Limits::default();
    ws.server_mut(id).expect("the server").host_key = Some("SHA256:abc".to_string());
    let plan = ws.plan_install(&ctx(ANNA, &limits), id, program).expect("a plan");
    let installed = Installed { version: format!("{} 0.1.0", program.bin()), changed: true, reached_by: sample_reach(program), next: None, in_the_way: None };
    ws.note_installed(&plan, &installed, 1_000).expect("noted");
}

/// The sample workspace with three Pages servers that have azproxy: their ids. The names of the programs are `proxy-1` to `proxy-3`.
pub(crate) fn with_proxies() -> (Workspace, Vec<Id>) {
    let limits = Limits::default();
    let mut ws = sample();
    let mut ids = Vec::new();
    for (name, host) in [("proxy-1", "198.51.100.11"), ("proxy-2", "198.51.100.12"), ("proxy-3", "198.51.100.13")] {
        let new = NewServer { name: name.to_string(), host: host.to_string(), port: 22, user: "root".to_string(), roles: vec![ServerRole::Pages] };
        let id = ws.add_server(new, &limits).expect("a Pages server").id;
        install(&mut ws, &id, Program::Azproxy);
        ids.push(id);
    }
    (ws, ids)
}

fn key<T: std::fmt::Debug>(result: Outcome<T>) -> String {
    result.expect_err("a refusal").key
}

#[test]
fn a_network_has_a_name_a_kind_and_no_member() {
    let (mut ws, _) = with_proxies();
    let limits = Limits::default();
    let id = ws.add_network(&ctx(ANNA, &limits), "  main ", NetworkKind::Pages).expect("a network").id;
    let network = ws.network(&id).expect("the network");
    assert_eq!((id.as_str(), network.name.as_str(), network.kind), ("net-1", "main", NetworkKind::Pages));
    assert!(network.members.is_empty());
    assert_eq!(ws.networks.rev, 1);
}

#[test]
fn only_admins_and_owners_change_networks() {
    let (mut ws, ids) = with_proxies();
    let limits = Limits::default();
    let net = ws.add_network(&ctx(ANNA, &limits), "main", NetworkKind::Pages).expect("a network").id;
    let c = ctx(BEN, &limits);
    assert_eq!(key(ws.add_network(&c, "other", NetworkKind::Pages)), "azworkspace-networks-not-allowed");
    assert_eq!(key(ws.set_network_member(&c, &net, &ids[0], true)), "azworkspace-networks-not-allowed");
    assert_eq!(key(ws.remove_network(&c, &net)), "azworkspace-networks-not-allowed");
    assert_eq!(ws.networks.rev, 1, "nothing changed");
}

#[test]
fn a_name_is_one_the_programs_take_and_new() {
    let (mut ws, _) = with_proxies();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let long = "x".repeat(NETWORK_NAME_MAX + 1);
    for (name, wanted) in [
        ("", "azworkspace-networks-name-empty"),
        ("   ", "azworkspace-networks-name-empty"),
        (".hidden", "azworkspace-networks-name-invalid"),
        ("-dash", "azworkspace-networks-name-invalid"),
        ("_line", "azworkspace-networks-name-invalid"),
        ("two words", "azworkspace-networks-name-invalid"),
        ("a/b", "azworkspace-networks-name-invalid"),
        (long.as_str(), "azworkspace-networks-name-invalid"),
    ] {
        assert_eq!(key(ws.add_network(&c, name, NetworkKind::Pages)), wanted, "{name:?}");
    }
    assert!(valid_name(&"x".repeat(NETWORK_NAME_MAX)) && valid_name("my_net-1.b"));
    ws.add_network(&c, "main", NetworkKind::Pages).expect("a network");
    assert_eq!(key(ws.add_network(&c, "MAIN", NetworkKind::Pages)), "azworkspace-networks-exists");
    ws.add_network(&c, "main", NetworkKind::Runners).expect("the same name for the other kind");
}

#[test]
fn the_list_of_networks_has_a_cap() {
    let (mut ws, _) = with_proxies();
    let limits = Limits { networks: 2, ..Limits::default() };
    let c = ctx(ANNA, &limits);
    ws.add_network(&c, "a", NetworkKind::Pages).expect("one");
    ws.add_network(&c, "b", NetworkKind::Pages).expect("two");
    let error = ws.add_network(&c, "c", NetworkKind::Pages).expect_err("full");
    assert_eq!((error.key.as_str(), error.get("max")), ("azworkspace-networks-limit", Some("2")));
}

#[test]
fn the_first_network_is_made_without_being_asked_and_shown_from_the_second() {
    let (mut ws, _) = with_proxies();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let first = ws.ensure_first_network(&c, NetworkKind::Pages).expect("default");
    assert_eq!(ws.network(&first).map(|n| n.name.as_str()), Some(DEFAULT_NETWORK));
    assert_eq!(ws.ensure_first_network(&c, NetworkKind::Pages).expect("the same"), first);
    assert!(!ws.networks_shown(NetworkKind::Pages));
    ws.add_network(&c, "edge", NetworkKind::Pages).expect("a second network");
    assert!(ws.networks_shown(NetworkKind::Pages));
    assert!(!ws.networks_shown(NetworkKind::Runners), "the runners have none");
    let mesh = ws.ensure_first_network(&c, NetworkKind::Runners).expect("main");
    assert_eq!(ws.network(&mesh).map(|n| n.name.as_str()), Some(MAIN_NETWORK));
}

#[test]
fn a_pages_server_that_nobody_placed_never_joins_a_network_with_another_name() {
    let (mut ws, _) = with_proxies();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let shop = ws.add_network(&c, "shop", NetworkKind::Pages).expect("a network").id;
    let first = ws.ensure_first_network(&c, NetworkKind::Pages).expect("default");
    assert_ne!(first, shop);
    assert_eq!(ws.network(&first).map(|n| n.name.as_str()), Some(DEFAULT_NETWORK));
}

#[test]
fn a_server_joins_when_the_program_is_on_it() {
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let (mut ws, ids) = with_proxies();
    let mail = ws.servers.iter().find(|s| s.roles.contains(&ServerRole::Mail)).map(|s| s.id.clone()).expect("the mail server");
    let net = ws.add_network(&c, "main", NetworkKind::Pages).expect("a network").id;
    assert_eq!(key(ws.set_network_member(&c, &net, &mail, true)), "azworkspace-networks-member-needs-program");
    let extra = ws.add_server(NewServer { name: "Fresh".to_string(), host: "198.51.100.20".to_string(), port: 22, user: "root".to_string(), roles: vec![ServerRole::Pages] }, &limits).expect("a server").id;
    let error = ws.set_network_member(&c, &net, &extra, true).expect_err("azproxy is not there");
    assert_eq!((error.key.as_str(), error.get("program")), ("azworkspace-networks-member-needs-program", Some("azproxy")));
    assert_eq!(ws.set_network_member(&c, &net, &ids[0], true).expect("joined"), Some("proxy-1".to_string()));
    assert_eq!(ws.set_network_member(&c, &net, &ids[0], true).expect("again"), None, "a second time changes nothing");
    assert_eq!(ws.network(&net).map(|n| n.members.clone()), Some(vec![ids[0].clone()]));
    assert_eq!(ws.set_network_member(&c, &net, &ids[0], false).expect("left"), Some("proxy-1".to_string()));
    assert_eq!(ws.set_network_member(&c, &net, &ids[0], false).expect("again"), None);
    assert!(ws.network(&net).is_some_and(|n| n.members.is_empty()));
}

#[test]
fn a_network_takes_at_most_fifteen_servers_by_default_and_the_cap_is_a_setting() {
    assert_eq!(Limits::default().network_vms, 15);
    let (mut ws, ids) = with_proxies();
    let limits = Limits { network_vms: 2, ..Limits::default() };
    let c = ctx(ANNA, &limits);
    let net = ws.add_network(&c, "main", NetworkKind::Pages).expect("a network").id;
    ws.set_network_member(&c, &net, &ids[0], true).expect("one");
    ws.set_network_member(&c, &net, &ids[1], true).expect("two");
    let error = ws.set_network_member(&c, &net, &ids[2], true).expect_err("full");
    assert_eq!((error.key.as_str(), error.get("max")), ("azworkspace-networks-limit-members", Some("2")));
}

#[test]
fn one_server_may_be_in_several_networks() {
    let (mut ws, ids) = with_proxies();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let main = ws.add_network(&c, "main", NetworkKind::Pages).expect("main").id;
    let edge = ws.add_network(&c, "edge", NetworkKind::Pages).expect("edge").id;
    ws.set_network_member(&c, &main, &ids[0], true).expect("in main");
    ws.set_network_member(&c, &edge, &ids[0], true).expect("in edge");
    let names: Vec<&str> = ws.networks_of_server(&ids[0]).iter().map(|n| n.name.as_str()).collect();
    assert_eq!(names, vec!["main", "edge"]);
    assert_eq!(ws.program_name(&ids[0], Program::Azproxy), "proxy-1", "one program, one name, in both networks");
}

#[test]
fn a_network_that_serves_a_page_is_not_taken_away() {
    let (mut ws, ids) = with_proxies();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let net = ws.add_network(&c, "main", NetworkKind::Pages).expect("main").id;
    ws.set_network_member(&c, &net, &ids[0], true).expect("a member");
    let page = ws.add_page(&c, "Company site", "Site.sdt", PageMode::Proxy).expect("a page").id;
    ws.set_page_network(&c, &page, &net, true).expect("served by main");
    assert_eq!(ws.pages_on_network(&net).len(), 1);
    let error = ws.remove_network(&c, &net).expect_err("in use");
    assert_eq!((error.key.as_str(), error.get("count")), ("azworkspace-networks-in-use", Some("1")));
    ws.set_page_network(&c, &page, &net, false).expect("moved away");
    ws.remove_network(&c, &net).expect("now it goes");
    assert!(ws.network(&net).is_none());
    assert_eq!(key(ws.remove_network(&c, &net)), "azworkspace-networks-unknown");
}

#[test]
fn what_a_network_should_be_names_the_machines_by_their_programs_and_says_the_terminal_line() {
    let (mut ws, ids) = with_proxies();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let net = ws.add_network(&c, "main", NetworkKind::Pages).expect("main").id;
    for id in &ids[..2] {
        ws.set_network_member(&c, &net, id, true).expect("a member");
    }
    let sync = ws.network_sync(&net).expect("what it should be");
    assert_eq!((sync.name.as_str(), sync.kind, sync.members.clone()), ("main", NetworkKind::Pages, vec!["proxy-1".to_string(), "proxy-2".to_string()]));
    assert_eq!(sync.show_command().as_deref(), Some("azproxy network"));
    assert_eq!(sync.create_command().as_deref(), Some("azproxy network create main"));
    assert_eq!(sync.remove_command("proxy-2").as_deref(), Some("azproxy network remove proxy-2"));
    let mesh = NetworkSync { name: "main".to_string(), kind: NetworkKind::Runners, members: Vec::new() };
    assert_eq!((mesh.show_command(), mesh.create_command(), mesh.remove_command("proxy-2")), (None, None, None), "azci has no such verb yet");
    assert_eq!(key(ws.network_sync("net-99")), "azworkspace-networks-unknown");
}

#[test]
fn the_candidates_say_which_servers_have_the_program() {
    let (mut ws, ids) = with_proxies();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let fresh = ws.add_server(NewServer { name: "Fresh".to_string(), host: "198.51.100.20".to_string(), port: 22, user: "root".to_string(), roles: vec![ServerRole::Pages] }, &limits).expect("a server").id;
    let net = ws.add_network(&c, "main", NetworkKind::Pages).expect("main").id;
    ws.set_network_member(&c, &net, &ids[0], true).expect("a member");
    let candidates = ws.network_candidates(&net);
    assert_eq!(candidates.iter().map(|c| (c.name.as_str(), c.ready)).collect::<Vec<_>>(), vec![("proxy-2", true), ("proxy-3", true), ("Fresh", false)]);
    assert!(candidates.iter().any(|c| c.server == fresh));
    assert!(ws.network_candidates("net-99").is_empty());
}

#[test]
fn the_rows_have_the_members_and_the_pages() {
    let (mut ws, ids) = with_proxies();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let net = ws.add_network(&c, "main", NetworkKind::Pages).expect("main").id;
    ws.set_network_member(&c, &net, &ids[1], true).expect("a member");
    let page = ws.add_page(&c, "Company site", "Site.sdt", PageMode::Proxy).expect("a page").id;
    ws.set_page_network(&c, &page, &net, true).expect("served");
    let rows = ws.network_rows();
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].name.as_str(), rows[0].kind), ("main", NetworkKind::Pages));
    assert_eq!(rows[0].members.iter().map(|m| (m.name.as_str(), m.proxy.as_str(), m.version.as_deref())).collect::<Vec<_>>(), vec![("proxy-2", "proxy-2", Some("azproxy 0.1.0"))]);
    assert_eq!(rows[0].pages, vec![(page, "Company site".to_string())]);
}

#[test]
fn what_the_machines_side_says_is_taken_in() {
    let (mut ws, ids) = with_proxies();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let main = ws.add_network(&c, "main", NetworkKind::Pages).expect("main").id;
    ws.set_network_member(&c, &main, &ids[0], true).expect("a member");
    let read = vec![
        NetworkSync { name: "main".to_string(), kind: NetworkKind::Pages, members: vec!["proxy-2".to_string(), "proxy-3".to_string(), "ghost".to_string(), "proxy-2".to_string()] },
        NetworkSync { name: "edge".to_string(), kind: NetworkKind::Pages, members: vec!["proxy-1".to_string()] },
        NetworkSync { name: "elsewhere".to_string(), kind: NetworkKind::Runners, members: vec!["proxy-1".to_string()] },
    ];
    let unknown = ws.note_networks(NetworkKind::Pages, &read, &limits);
    assert_eq!(unknown, vec!["ghost".to_string()]);
    assert_eq!(ws.network(&main).map(|n| n.members.clone()), Some(vec![ids[1].clone(), ids[2].clone()]), "the machines' side wins");
    let edge = ws.networks_of_kind(NetworkKind::Pages).into_iter().find(|n| n.name == "edge").expect("a new network");
    assert_eq!(edge.members, vec![ids[0].clone()]);
    assert!(ws.networks_of_kind(NetworkKind::Runners).is_empty(), "another kind is left alone");
}

#[test]
fn what_another_computer_changed_is_taken_over_and_said() {
    let (mut ws, ids) = with_proxies();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let main = ws.add_network(&c, "main", NetworkKind::Pages).expect("main").id;
    ws.set_network_member(&c, &main, &ids[0], true).expect("a member");
    ws.set_network_member(&c, &main, &ids[1], true).expect("a member");
    let names = |names: &[&str]| names.iter().map(ToString::to_string).collect::<Vec<_>>();
    let learned = Learned::of(&names(&["proxy-1", "proxy-2"]), &names(&["ghost", "proxy-2", "proxy-3"]));
    let words = ws.learn(NetworkKind::Pages, "main", &learned, &limits).expect("something new");
    assert_eq!((words.key.as_str(), words.get("joined"), words.get("left")), ("azworkspace-networks-learned-both", Some("ghost, proxy-3"), Some("proxy-1")));
    assert_eq!(ws.network(&main).map(|n| n.members.clone()), Some(vec![ids[1].clone(), ids[2].clone()]), "a server that this workspace does not have is only said");
    let rev = ws.networks.rev;
    assert_eq!(ws.learn(NetworkKind::Pages, "main", &Learned::default(), &limits), None);
    assert_eq!(ws.networks.rev, rev, "nothing was new");
}

#[test]
fn a_network_the_other_side_does_not_know_is_kept() {
    let (mut ws, ids) = with_proxies();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let net = ws.add_network(&c, "main", NetworkKind::Pages).expect("main").id;
    ws.set_network_member(&c, &net, &ids[0], true).expect("a member");
    let unknown = ws.note_networks(NetworkKind::Pages, &[], &limits);
    assert!(unknown.is_empty());
    assert_eq!(ws.network(&net).map(|n| n.members.len()), Some(1));
}

#[test]
fn a_server_that_is_gone_leaves_the_networks_and_the_pages() {
    let (mut ws, ids) = with_proxies();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let net = ws.add_network(&c, "main", NetworkKind::Pages).expect("main").id;
    for id in &ids[..2] {
        ws.set_network_member(&c, &net, id, true).expect("a member");
    }
    let page = ws.add_page(&c, "Company site", "Site.sdt", PageMode::Proxy).expect("a page").id;
    ws.set_page_network(&c, &page, &net, true).expect("served");
    assert_eq!(ws.page(&page).map(|p| p.vms.len()), Some(2));
    assert!(ws.remove_server(&ids[0]));
    assert_eq!(ws.network(&net).map(|n| n.members.clone()), Some(vec![ids[1].clone()]));
    assert_eq!(ws.page(&page).map(|p| p.vms.clone()), Some(vec![ids[1].clone()]));
    // A change that waits is said while a server is there that it can be sent to.
    let waits = Sent::NotYet(NotYet::Silent);
    for (server, left) in [(&ids[2], waits), (&ids[1], Sent::NotKnown)] {
        ws.note_sent(NetworkKind::Pages, "main", waits);
        assert!(ws.remove_server(server));
        assert_eq!(ws.network(&net).map(|n| n.sent), Some(left));
    }
}

#[test]
fn healing_drops_what_does_not_fit_and_keeps_the_rest() {
    let (mut ws, ids) = with_proxies();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let net = ws.add_network(&c, "main", NetworkKind::Pages).expect("main").id;
    ws.set_network_member(&c, &net, &ids[0], true).expect("a member");
    let mail = ws.servers.iter().find(|s| s.roles.contains(&ServerRole::Mail)).map(|s| s.id.clone()).expect("the mail server");
    if let Some(network) = ws.networks.list.iter_mut().find(|n| n.id == net) {
        network.members.extend([ids[0].clone(), "srv-gone".to_string(), mail, ids[1].clone()]);
    }
    ws.networks.list.push(ws.networks.list[0].clone());
    let page = ws.add_page(&c, "Company site", "Site.sdt", PageMode::Proxy).expect("a page").id;
    ws.pages.get_mut(&page).expect("the page").networks = vec![net.clone(), "net-gone".to_string(), net.clone()];
    let notes = ws.heal_pages(&limits);
    assert_eq!(ws.network(&net).map(|n| n.members.clone()), Some(vec![ids[0].clone(), ids[1].clone()]));
    assert_eq!(ws.networks.list.len(), 1, "a repeated id is dropped");
    assert_eq!(ws.page(&page).map(|p| p.networks.clone()), Some(vec![net]));
    assert_eq!(ws.page(&page).map(|p| p.vms.clone()), Some(vec![ids[0].clone(), ids[1].clone()]));
    assert_eq!(notes.len(), 1);
}

#[test]
fn healing_cuts_the_lists_to_their_caps() {
    let (mut ws, ids) = with_proxies();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let net = ws.add_network(&c, "main", NetworkKind::Pages).expect("main").id;
    for id in &ids {
        ws.set_network_member(&c, &net, id, true).expect("a member");
    }
    ws.add_network(&c, "edge", NetworkKind::Pages).expect("edge");
    let tight = Limits { networks: 1, network_vms: 2, ..Limits::default() };
    let dropped = ws.heal_networks(&tight);
    assert_eq!((ws.networks.list.len(), ws.network(&net).map(|n| n.members.len())), (1, Some(2)));
    assert_eq!(dropped, 2);
}

#[test]
fn a_network_saves_and_loads_and_an_old_file_has_none() {
    let (mut ws, ids) = with_proxies();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    assert!(!serde_json::to_string(&ws).expect("the file").contains("\"networks\""), "no networks, no section");
    let net = ws.add_network(&c, "main", NetworkKind::Pages).expect("main").id;
    ws.set_network_member(&c, &net, &ids[0], true).expect("a member");
    let text = serde_json::to_string(&ws).expect("the file");
    let back: Workspace = serde_json::from_str(&text).expect("read again");
    assert_eq!(back, ws);
    let old = text.replace(&format!(",\"networks\":{}", serde_json::to_string(&ws.networks).expect("networks")), "");
    let loaded: Workspace = serde_json::from_str(&old).expect("an old file");
    assert!(loaded.networks.is_empty());
}

#[test]
fn the_notification_of_a_request_is_on_by_default_and_a_choice_to_turn_off_is_saved() {
    let (mut ws, _) = with_proxies();
    assert!(ws.networks.notify_requests, "on by default");
    assert!(ws.networks.is_empty(), "the default is no section of the file");
    let rev = ws.networks.rev;
    ws.set_notify_requests(true);
    assert_eq!(ws.networks.rev, rev, "nothing changed");
    ws.set_notify_requests(false);
    assert!(!ws.networks.notify_requests && ws.networks.rev > rev);
    let text = serde_json::to_string(&ws).expect("the file");
    assert!(text.contains("\"notify_requests\":false"), "the choice is in the file");
    let back: Workspace = serde_json::from_str(&text).expect("read again");
    assert!(!back.networks.notify_requests);
    let old = serde_json::to_string(&Workspace::default()).expect("the file");
    let loaded: Workspace = serde_json::from_str(&old).expect("an old file");
    assert!(loaded.networks.notify_requests, "a file without the choice has it on");
}

#[test]
fn the_label_of_a_machine_is_the_name_of_its_server() {
    let (ws, _) = with_proxies();
    assert_eq!(ws.proxy_label("proxy-2"), "proxy-2");
    assert_eq!(ws.proxy_label("nobody"), "nobody");
}
