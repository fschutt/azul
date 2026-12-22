use std::path::PathBuf;

use azworkspace_core::{admin_model::Workspace, limits::Limits};

use super::*;
use crate::{ws::Services, ws_actions::{reduce as press, Act}};

fn window() -> Ws {
    let mut services = Services::sample();
    services.backends.fleet = std::sync::Arc::new(azworkspace_core::fleet_fake::FakeFleet::new());
    Ws::with(PathBuf::from("/nonexistent"), Workspace::default(), Limits::default(), services, None)
}

/// Runs every job of `effects` and what follows from its answers, as the window does.
fn settle(ws: &mut Ws, effects: Vec<Effect>) {
    let mut jobs: Vec<WsJob> = effects.into_iter().filter_map(|effect| if let Effect::Job(job) = effect { Some(*job) } else { None }).collect();
    while let Some(job) = jobs.pop() {
        let mut said = Vec::new();
        let answer = crate::ws_jobs::run_with(job, &Limits::default(), &mut |one| said.push(one));
        said.push(answer);
        ws.running = ws.running.saturating_sub(1);
        for one in said {
            let next = crate::ws_jobs::apply(ws, one);
            ws.running += next.jobs.len();
            jobs.extend(next.jobs);
        }
    }
}

#[test]
fn from_an_empty_window_to_an_updated_network_and_back() {
    let mut ws = window();
    let effects = press(&mut ws, Act::Fleet(FleetAct::PickFolder));
    assert!(effects.contains(&Effect::PickFolder), "a new workspace has an owner who may import");
    let effects = press(&mut ws, Act::Fleet(FleetAct::Import("/old/home".to_string())));
    settle(&mut ws, effects);
    assert!(matches!(&ws.sheet, Sheet::Fleet(FleetSheet::Keys { .. })));
    press(&mut ws, Act::CloseSheet);
    assert_eq!((ws.workspace.servers.len(), ws.running), (2, 0));
    assert_eq!(lines(&ws).len(), 1);
    let network = ws.workspace.networks.list[0].id.clone();
    let effects = press(&mut ws, Act::Fleet(FleetAct::Update(None)));
    settle(&mut ws, effects);
    assert!(lines(&ws).is_empty());
    press(&mut ws, Act::Fleet(FleetAct::AskBack(network.clone())));
    let effects = press(&mut ws, Act::Fleet(FleetAct::Back(network)));
    settle(&mut ws, effects);
    assert_eq!((lines(&ws).len(), ws.running, ws.sheet == Sheet::None), (1, 0, true));
}

/// A server with a key and a confirmed host key, as it is after the first sign-in.
fn add(ws: &mut Ws, name: &str, host: &str) -> String {
    let new = azworkspace_core::admin_model::NewServer { name: name.to_string(), host: host.to_string(), port: 22, user: "root".to_string(), roles: vec![azworkspace_core::admin_model::ServerRole::Pages] };
    let id = ws.workspace.add_server(new, &Limits::default()).expect("a server").id;
    let server = ws.workspace.server_mut(&id).expect("the server");
    server.host_key = Some("SHA256:c2FtcGxlLWhvc3Qta2V5LW9mLXRoZS1zZXJ2ZXI".to_string());
    server.key = Some(azworkspace_core::ssh_keys::KeyRef { label: "server".to_string(), path: "/home/me/.ssh/id_ed25519".to_string(), algorithm: String::new(), public_line: None, fingerprint: None, key_id: None, generated: false });
    id
}

fn look(ws: &mut Ws, id: &str) {
    let job = find_job(ws, id).expect("a look at a server nobody looked at");
    ws.running += 1;
    settle(ws, vec![Effect::Job(Box::new(job))]);
}

fn says(ws: &Ws, id: &str) -> String {
    fn texts(dom: &Dom, out: &mut String) {
        if let Some(text) = dom.root.node_type.get_text().into_option() {
            out.push_str(text.as_str());
            out.push('\n');
        }
        for child in dom.children.as_slice() {
            texts(child, out);
        }
    }
    let mut all = String::new();
    texts(&crate::ws_host_programs::card_of(ws, &RefAny::new(0u8), ws.workspace.server(id).expect("the server")), &mut all);
    all
}

/// The live servers ran azproxy long before AzWorkspace: their cards must never say that nothing is installed.
#[test]
fn a_new_server_is_looked_at_and_what_runs_there_is_taken_over() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    ws.services.backends.fleet = std::sync::Arc::new(azworkspace_core::fleet_fake::FakeFleet::new().running_on("203.0.113.10"));
    let id = add(&mut ws, "one", "203.0.113.10");
    assert!(says(&ws, &id).contains("Not looked at yet") && !says(&ws, &id).contains("Not installed"));
    look(&mut ws, &id);
    let server = ws.workspace.server(&id).expect("the server");
    assert_eq!(server.programs.iter().map(|p| p.version.as_str()).collect::<Vec<_>>(), ["azproxy 0.2.0"]);
    // no list counts before the keys of its folder are here: it is in no network, and it is out of date all the same
    assert_eq!((ws.workspace.networks.list.len(), lines(&ws).len(), ws.running), (0, 1, 0));
    assert!(find_job(&ws, &id).is_none(), "what is known is not looked for again");
}

#[test]
fn a_new_server_with_nothing_on_it_says_so_after_the_look_and_without_a_message() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    let id = add(&mut ws, "bare", "203.0.113.12");
    look(&mut ws, &id);
    assert_eq!((ws.notice.clone(), ws.workspace.networks.list.len(), ws.running), (None, 0, 0));
    assert!(says(&ws, &id).contains("Not installed"));
}

/// Finding 5 of the first review: after a sign-out in the middle of "Update all" the buttons did nothing until the app started again. And
/// the second look: while the update runs, signed in or not, nothing takes the records away that its way back needs.
#[test]
fn an_update_counts_as_running_until_its_end_and_not_a_moment_longer() {
    let mut ws = window();
    let effects = press(&mut ws, Act::Fleet(FleetAct::Import("/old/home".to_string())));
    settle(&mut ws, effects);
    let effects = press(&mut ws, Act::Fleet(FleetAct::Update(None)));
    ws.lock();
    let server = ws.workspace.servers[0].id.clone();
    for act in [Act::Fleet(FleetAct::PickFolder), Act::Fleet(FleetAct::Import("/old/home".to_string())), Act::RemoveServer(server), Act::Fleet(FleetAct::Update(None))] {
        let refused = press(&mut ws, act);
        assert!(refused.iter().all(|effect| !matches!(effect, Effect::Job(_) | Effect::PickFolder)), "{refused:?}");
        assert!(ws.fleet_ui.running());
    }
    assert_eq!(ws.workspace.servers.len(), 2);
    settle(&mut ws, effects);
    assert!(!ws.fleet_ui.running());
    assert!(press(&mut ws, Act::Fleet(FleetAct::PickFolder)).contains(&Effect::PickFolder));
}

/// Finding 1 of the second review, the owner's own path: the servers first, under names of his own, then the folder that the window asks
/// for. The networks came over empty, and no page could be pushed.
#[test]
fn servers_first_and_the_folder_second_fills_the_networks() {
    let mut ws = window();
    ws.services.backends.fleet = std::sync::Arc::new(azworkspace_core::fleet_fake::FakeFleet::new().running_on("203.0.113.10").running_on("203.0.113.11"));
    let (one, two) = (add(&mut ws, "My first", "203.0.113.10"), add(&mut ws, "", "203.0.113.11"));
    look(&mut ws, &one);
    assert_eq!(ws.notice.as_ref().map(|words| words.key.as_str()), Some("azworkspace-fleet-other-owner"));
    look(&mut ws, &two);
    let effects = press(&mut ws, Act::Fleet(FleetAct::Import("/old/home".to_string())));
    settle(&mut ws, effects);
    assert_eq!(ws.workspace.servers.len(), 2, "the same servers, not new ones");
    let network = ws.workspace.networks.list[0].clone();
    assert_eq!((network.name.as_str(), network.members.clone()), ("mesh", vec![one, two]));
    assert_eq!(ws.workspace.network_proxies(&network.id), ["vps1", "vps2"]);
    assert_eq!(lines(&ws).len(), 1, "one network is out of date, and no server stands beside it");
}

/// Finding 4 of the second review: azproxy keeps a list of its own.
#[test]
fn a_server_that_is_removed_leaves_azproxy_too() {
    let mut ws = window();
    let fleet = std::sync::Arc::new(azworkspace_core::fleet_fake::FakeFleet::new());
    ws.services.backends.fleet = fleet.clone();
    let effects = press(&mut ws, Act::Fleet(FleetAct::Import("/old/home".to_string())));
    settle(&mut ws, effects);
    let bare = add(&mut ws, "bare", "203.0.113.12");
    for id in [ws.workspace.servers[0].id.clone(), bare] {
        let effects = press(&mut ws, Act::RemoveServer(id));
        settle(&mut ws, effects);
    }
    let calls = fleet.calls();
    assert!(calls.contains(&"forget vps1 203.0.113.10:22".to_string()) && calls.contains(&"forget - 203.0.113.12:22".to_string()), "{calls:?}");
    assert_eq!((ws.workspace.servers.len(), ws.running), (1, 0));
}
