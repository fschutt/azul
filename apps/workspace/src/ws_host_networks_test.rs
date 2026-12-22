use std::path::PathBuf;

use azworkspace_core::{
    groups::day_of,
    limits::Limits,
    networks_sample::{sample_world, SAMPLE_SECONDS},
};

use super::*;
use crate::{ws::Services, ws_backends::stand_in, ws_e2e::press, ws_actions::Act};

/// The sample with two networks of pages (`main` with two servers, `edge` with one) and the machines that match it.
fn window() -> Ws {
    let (workspace, machines) = sample_world();
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), workspace, Limits::default(), Services::sample(), None);
    stand_in(&mut ws, machines);
    ws.groups_ui.today = Some(day_of(SAMPLE_SECONDS));
    ws
}

fn network(ws: &Ws, name: &str, kind: NetworkKind) -> String {
    ws.workspace.networks_of_kind(kind).iter().find(|n| n.name == name).map(|n| n.id.clone()).expect("a network")
}

fn notice_key(ws: &Ws) -> Option<&str> {
    ws.notice.as_ref().map(|words| words.key.as_str())
}

fn go(ws: &mut Ws, act: NetworksAct) -> Vec<Effect> {
    let mut out = Vec::new();
    reduce(ws, act, &mut out);
    out
}

#[test]
fn the_tab_is_there_from_the_second_network_on_and_only_in_the_sections_with_networks() {
    let mut ws = window();
    ws.open_section(Section::Pages);
    assert_eq!(ws.views().last(), Some(&View::Networks));
    assert_eq!(ws.views().len(), Section::Pages.views().len() + 1);
    ws.open_section(Section::Runners);
    assert!(!ws.views().contains(&View::Networks), "one network of runners is not shown");
    ws.open_section(Section::Servers);
    assert_eq!(ws.views(), Section::Servers.views().to_vec());
}

/// The share links are there for the pages that have one.
#[test]
fn the_tab_of_the_share_links_goes_with_the_last_link_page() {
    let mut ws = window();
    ws.open_section(Section::Pages);
    assert!(ws.views().contains(&View::Links));
    ws.workspace.pages.list.retain(|page| page.mode != PageMode::Link);
    assert!(!ws.views().contains(&View::Links));
}

#[test]
fn the_open_view_follows_the_dynamic_tab_and_falls_back_when_it_goes() {
    let mut ws = window();
    ws.open_section(Section::Pages);
    ws.tab = ws.views().len() - 1;
    assert_eq!(ws.view(), View::Networks);
    ws.open_section(Section::Runners);
    ws.tab = 9;
    assert_eq!(ws.view(), *Section::Runners.views().last().expect("a view"));
}

#[test]
fn the_network_shown_is_the_one_chosen_and_else_the_first_of_the_kind() {
    let mut ws = window();
    let (main, edge) = (network(&ws, "main", NetworkKind::Pages), network(&ws, "edge", NetworkKind::Pages));
    assert_eq!(open_network(&ws, NetworkKind::Pages), Some(main.clone()));
    go(&mut ws, NetworksAct::Open(edge.clone()));
    assert_eq!(open_network(&ws, NetworkKind::Pages), Some(edge.clone()));
    assert_ne!(open_network(&ws, NetworkKind::Runners), Some(edge), "a network of another kind is not shown");
    ws.networks_ui.open = Some("net-gone".to_string());
    assert_eq!(open_network(&ws, NetworkKind::Pages), Some(main));
}

#[test]
fn a_phone_opens_a_network_as_a_sheet_and_a_desktop_beside_the_list() {
    let mut ws = window();
    let edge = network(&ws, "edge", NetworkKind::Pages);
    go(&mut ws, NetworksAct::Open(edge.clone()));
    assert_eq!(ws.sheet, Sheet::None);
    ws.phone = true;
    go(&mut ws, NetworksAct::Open(edge.clone()));
    assert_eq!(ws.sheet, Sheet::Networks(NetworkSheet::Network { id: edge }));
}

#[test]
fn a_network_is_made_with_a_name_and_the_machines_are_asked_to_match() {
    let mut ws = window();
    go(&mut ws, NetworksAct::Sheet(NetworkSheet::New { kind: NetworkKind::Pages }));
    assert_eq!(ws.sheet, Sheet::Networks(NetworkSheet::New { kind: NetworkKind::Pages }));
    ws.networks_ui.drafts.name = "eu-west".to_string();
    let out = go(&mut ws, NetworksAct::Create(NetworkKind::Pages));
    let made = network(&ws, "eu-west", NetworkKind::Pages);
    assert_eq!(ws.networks_ui.open.as_deref(), Some(made.as_str()));
    assert_eq!(ws.sheet, Sheet::None);
    assert!(ws.networks_ui.drafts.name.is_empty());
    assert!(out.iter().any(|e| matches!(e, Effect::Save)));
    assert!(out.iter().any(|e| matches!(e, Effect::Job(_))), "the machines are asked to make it too");
}

#[test]
fn a_name_the_programs_do_not_take_is_refused_in_words_and_the_form_stays() {
    let mut ws = window();
    go(&mut ws, NetworksAct::Sheet(NetworkSheet::New { kind: NetworkKind::Pages }));
    ws.networks_ui.drafts.name = "-bad name".to_string();
    go(&mut ws, NetworksAct::Enter);
    assert_eq!(notice_key(&ws), Some("azworkspace-networks-name-invalid"));
    assert_eq!(ws.sheet, Sheet::Networks(NetworkSheet::New { kind: NetworkKind::Pages }));
    ws.networks_ui.drafts.name = "main".to_string();
    go(&mut ws, NetworksAct::Create(NetworkKind::Pages));
    assert_eq!(notice_key(&ws), Some("azworkspace-networks-exists"));
}

#[test]
fn a_server_joins_a_network_and_leaves_it_and_the_machines_follow() {
    let mut ws = window();
    let edge = network(&ws, "edge", NetworkKind::Pages);
    let server = ws.workspace.network_candidates(&edge).iter().find(|c| c.ready).map(|c| c.server.clone()).expect("a server that could join");
    let out = go(&mut ws, NetworksAct::Member { id: edge.clone(), server: server.clone(), on: true });
    assert!(ws.workspace.network(&edge).expect("the network").members.contains(&server));
    assert!(out.iter().any(|e| matches!(e, Effect::Save)));
    assert!(out.iter().any(|e| matches!(e, Effect::Job(_))));
    go(&mut ws, NetworksAct::Member { id: edge.clone(), server: server.clone(), on: false });
    assert!(!ws.workspace.network(&edge).expect("the network").members.contains(&server));
}

#[test]
fn a_server_without_the_program_is_refused_in_words() {
    let mut ws = window();
    let edge = network(&ws, "edge", NetworkKind::Pages);
    let id = ws.workspace.servers.iter().find(|s| s.roles.contains(&azworkspace_core::admin_model::ServerRole::Mail)).map(|s| s.id.clone()).expect("a server");
    ws.workspace.server_mut(&id).expect("the server").roles.push(azworkspace_core::admin_model::ServerRole::Pages);
    go(&mut ws, NetworksAct::Member { id: edge, server: id, on: true });
    assert_eq!(notice_key(&ws), Some("azworkspace-networks-member-needs-program"));
}

#[test]
fn a_page_is_put_in_a_network_and_taken_out_with_the_command_that_ends_the_serving() {
    let mut ws = window();
    let edge = network(&ws, "edge", NetworkKind::Pages);
    let docs = ws.workspace.pages.list.iter().find(|p| p.name == "Documentation").map(|p| p.id.clone()).expect("a page");
    go(&mut ws, NetworksAct::PageNetwork { page: docs.clone(), network: edge.clone(), on: true });
    assert_eq!(notice_key(&ws), Some("azworkspace-pages-network-added"));
    assert!(ws.workspace.page(&docs).expect("the page").networks.contains(&edge));
    go(&mut ws, NetworksAct::PageNetwork { page: docs.clone(), network: edge.clone(), on: false });
    let words = ws.notice.clone().expect("a notice");
    assert_eq!(words.key, "azworkspace-pages-network-removed");
    assert!(words.get("command").is_some_and(|c| c.starts_with("azproxy site remove")), "the command is in the words");
    assert!(!ws.workspace.page(&docs).expect("the page").networks.contains(&edge));
}

#[test]
fn a_person_who_may_not_change_the_servers_changes_no_network() {
    let mut ws = window();
    ws.groups_ui.actor = Some("ben@example.org".to_string());
    go(&mut ws, NetworksAct::Sheet(NetworkSheet::New { kind: NetworkKind::Pages }));
    assert_eq!(notice_key(&ws), Some("azworkspace-networks-not-allowed"));
    assert_eq!(ws.sheet, Sheet::None);
    let before = ws.workspace.networks.list.len();
    let main = network(&ws, "main", NetworkKind::Pages);
    let server = ws.workspace.network(&main).expect("the network").members[0].clone();
    go(&mut ws, NetworksAct::Member { id: main.clone(), server, on: false });
    assert_eq!(notice_key(&ws), Some("azworkspace-networks-not-allowed"));
    assert_eq!(ws.workspace.network(&main).expect("the network").members.len(), 2);
    assert_eq!(ws.workspace.networks.list.len(), before);
}

#[test]
fn a_phone_goes_back_to_the_network_after_a_sheet_is_done() {
    let mut ws = window();
    ws.phone = true;
    let edge = network(&ws, "edge", NetworkKind::Pages);
    let main = network(&ws, "main", NetworkKind::Pages);
    let server = ws.workspace.network(&main).expect("the network").members[0].clone();
    go(&mut ws, NetworksAct::Sheet(NetworkSheet::AddServer { id: edge.clone() }));
    go(&mut ws, NetworksAct::Back(Some(edge.clone())));
    assert_eq!(ws.sheet, Sheet::Networks(NetworkSheet::Network { id: edge.clone() }));
    go(&mut ws, NetworksAct::Back(None));
    assert_eq!(ws.sheet, Sheet::None);
    go(&mut ws, NetworksAct::Sheet(NetworkSheet::RemoveServer { id: main.clone(), server: server.clone() }));
    go(&mut ws, NetworksAct::Member { id: main.clone(), server, on: false });
    assert_eq!(ws.sheet, Sheet::Networks(NetworkSheet::Network { id: main }));
}

#[test]
fn the_networks_of_a_kind_are_found_from_a_program_and_the_tab_opens_where_it_can() {
    let mut ws = window();
    open_networks(&mut ws, NetworkKind::Pages);
    assert_eq!(ws.section, Section::Pages);
    assert_eq!(ws.view(), View::Networks);
    open_networks(&mut ws, NetworkKind::Runners);
    assert_eq!(ws.section, Section::Runners);
    assert_eq!(ws.view(), View::Runners, "one network is not a tab: the machines tab has the card");
}

#[test]
fn the_sheets_have_names_for_the_state_op() {
    assert_eq!(ws_networks::name(&NetworkSheet::Network { id: "n".into() }), "network");
    assert_eq!(ws_networks::name(&NetworkSheet::New { kind: NetworkKind::Pages }), "network-new");
    assert_eq!(ws_networks::name(&NetworkSheet::AddServer { id: "n".into() }), "network-add-server");
    assert_eq!(ws_networks::name(&NetworkSheet::RemoveServer { id: "n".into(), server: "s".into() }), "network-remove-server");
}

#[test]
fn a_key_press_in_the_name_field_makes_the_network() {
    let mut ws = window();
    press(&mut ws, Act::Networks(NetworksAct::Sheet(NetworkSheet::New { kind: NetworkKind::Pages })));
    ws.networks_ui.drafts.name = "ops".to_string();
    press(&mut ws, Act::Networks(NetworksAct::Enter));
    assert!(ws.workspace.networks_of_kind(NetworkKind::Pages).iter().any(|n| n.name == "ops"));
}
