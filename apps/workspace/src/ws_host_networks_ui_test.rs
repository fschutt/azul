use std::path::PathBuf;

use azul_appkit::{azlin_config::AzlinConfig, pieces};
use azworkspace_core::{
    groups::day_of,
    limits::Limits,
    networks_sample::{sample_world, SAMPLE_SECONDS},
    pages_sample::sample_with_pages,
};

use super::*;
use crate::{has_id, ws::Services, ws_nav::Section};

fn app() -> RefAny {
    RefAny::new(())
}

/// A window on the sample with two networks of pages, on the section `section`.
fn manager(section: Section) -> Manager {
    let (config, _) = AzlinConfig::parse("{}");
    let mut m = Manager::for_test(PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json"), config.updates);
    let (workspace, machines) = sample_world();
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), workspace, Limits::default(), Services::sample(), None);
    crate::ws_backends::stand_in(&mut ws, machines);
    ws.groups_ui.today = Some(day_of(SAMPLE_SECONDS));
    ws.open_section(section);
    m.ws = ws;
    m
}

fn texts(dom: &Dom, out: &mut Vec<String>) {
    if let Some(text) = dom.root.node_type.get_text().into_option() {
        out.push(text.as_str().to_string());
    }
    for child in dom.children.as_slice() {
        texts(child, out);
    }
}

fn said_on(dom: &Dom) -> String {
    let mut all = Vec::new();
    texts(dom, &mut all);
    all.join("\n")
}

fn assert_ids(dom: &Dom, present: &[&str], absent: &[&str]) {
    for id in present {
        assert!(has_id(dom, id), "{id} is on the page");
    }
    for id in absent {
        assert!(!has_id(dom, id), "{id} is not on the page");
    }
}

fn network(ws: &Ws, name: &str, kind: NetworkKind) -> String {
    ws.workspace.networks_of_kind(kind).iter().find(|n| n.name == name).map(|n| n.id.clone()).expect("a network")
}

#[test]
fn the_tab_lists_the_networks_and_shows_the_open_one_beside_the_list() {
    let _words = crate::l10n::in_english();
    let m = manager(Section::Servers);
    let dom = page(&m, &app());
    assert_ids(
        &dom,
        &[
            "workspace-page-networks",
            "workspace-network-new-pages",
            "workspace-network-new-runners",
            "workspace-network-row-0",
            "workspace-network-row-1",
            "workspace-network-detail",
            "workspace-network-add-server",
            "workspace-network-member-0",
            "workspace-network-member-1",
            "workspace-network-page-0",
            "workspace-network-page-1",
            "workspace-network-command",
        ],
        &["workspace-network-row-3", "workspace-network-member-2", "workspace-network-page-2", "workspace-networks-empty"],
    );
    let said = said_on(&dom);
    assert!(said.contains("main") && said.contains("edge"));
    assert!(said.contains("Company site") && said.contains("Documentation"));
}

#[test]
fn another_network_opens_with_its_own_servers_and_pages() {
    let _words = crate::l10n::in_english();
    let mut m = manager(Section::Pages);
    m.ws.networks_ui.open = Some(network(&m.ws, "edge", NetworkKind::Pages));
    let dom = page(&m, &app());
    assert_ids(&dom, &["workspace-network-member-0", "workspace-network-page-0"], &["workspace-network-member-1", "workspace-network-page-1"]);
    assert!(said_on(&dom).contains("Press kit"));
}

#[test]
fn on_a_phone_the_list_is_the_page_and_the_network_is_a_sheet() {
    let _words = crate::l10n::in_english();
    let mut m = manager(Section::Pages);
    m.ws.phone = true;
    let dom = page(&m, &app());
    assert_ids(&dom, &["workspace-network-row-0", "workspace-network-row-1"], &["workspace-network-detail"]);
}

#[test]
fn a_workspace_without_a_network_says_so() {
    let _words = crate::l10n::in_english();
    let mut m = manager(Section::Servers);
    m.ws.workspace.networks.list.clear();
    let dom = page(&m, &app());
    assert_ids(&dom, &["workspace-page-networks", "workspace-networks-empty"], &["workspace-network-new-pages"]);
}

#[test]
fn the_card_of_an_unknown_network_says_that_none_is_open() {
    let _words = crate::l10n::in_english();
    let m = manager(Section::Pages);
    let dom = network_card(&m.ws, &app(), "net-gone");
    assert!(has_id(&dom, "workspace-network-detail"));
    assert!(!has_id(&dom, "workspace-network-add-server"));
}

#[test]
fn a_network_of_runners_has_no_pages_and_no_command_of_azproxy() {
    let _words = crate::l10n::in_english();
    let m = manager(Section::Runners);
    let id = network(&m.ws, "main", NetworkKind::Runners);
    let dom = network_card(&m.ws, &app(), &id);
    assert_ids(&dom, &["workspace-network-detail", "workspace-network-add-server"], &["workspace-network-page-0", "workspace-network-no-pages", "workspace-network-command"]);
}

#[test]
fn with_one_network_the_tab_is_replaced_by_a_hint_that_tells_how_to_make_another() {
    let _words = crate::l10n::in_english();
    let m = manager(Section::Runners);
    let dom = hint(&m.ws, &app(), NetworkKind::Runners).expect("one network of runners: the hint");
    assert_ids(&dom, &["workspace-networks-hint-runners", "workspace-networks-hint-runners-new"], &[]);
    assert!(said_on(&dom).contains("keeps some runners apart"));
    assert!(hint(&m.ws, &app(), NetworkKind::Pages).is_none(), "two networks of pages: the tab is there");
}

#[test]
fn a_person_who_may_not_change_the_servers_sees_the_button_off_not_missing() {
    let _words = crate::l10n::in_english();
    let mut m = manager(Section::Runners);
    m.ws.groups_ui.actor = Some("ben@example.org".to_string());
    let dom = hint(&m.ws, &app(), NetworkKind::Runners).expect("the hint");
    assert!(has_id(&dom, "workspace-networks-hint-runners-new"));
    let mut pages = manager(Section::Pages);
    pages.ws.groups_ui.actor = Some("ben@example.org".to_string());
    let page_dom = page(&pages, &app());
    assert_ids(&page_dom, &["workspace-network-new-pages", "workspace-network-add-server"], &[]);
}

#[test]
fn the_form_of_a_new_network_shows_the_command_as_soon_as_there_is_a_name() {
    let _words = crate::l10n::in_english();
    let mut m = manager(Section::Pages);
    let new = NetworkSheet::New { kind: NetworkKind::Pages };
    let (title, dom) = sheet(&m.ws, &app(), &new);
    assert_eq!(title, "azworkspace-networks-sheet-new");
    assert_ids(&dom, &["workspace-network-name", "workspace-network-create", "workspace-sheet-cancel"], &["workspace-network-new-command"]);
    m.ws.networks_ui.drafts.name = "eu-west".to_string();
    let (_, dom) = sheet(&m.ws, &app(), &new);
    assert!(has_id(&dom, "workspace-network-new-command"));
    assert!(said_on(&dom).contains("azproxy network create eu-west"), "{}", said_on(&dom));
    let (_, runners) = sheet(&m.ws, &app(), &NetworkSheet::New { kind: NetworkKind::Runners });
    assert!(!has_id(&runners, "workspace-network-new-command"), "azci has no verb for it: no line");
}

#[test]
fn the_servers_that_could_join_have_a_button_that_matches_whether_their_program_is_there() {
    let _words = crate::l10n::in_english();
    let mut m = manager(Section::Pages);
    let edge = network(&m.ws, "edge", NetworkKind::Pages);
    // a server of the pages role without the program
    let added = m
        .ws
        .workspace
        .add_server(
            azworkspace_core::admin_model::NewServer {
                name: "Fresh VM".to_string(),
                host: "198.51.100.77".to_string(),
                port: 22,
                user: "root".to_string(),
                roles: vec![azworkspace_core::admin_model::ServerRole::Pages],
            },
            &Limits::default(),
        )
        .expect("a server");
    let (title, dom) = sheet(&m.ws, &app(), &NetworkSheet::AddServer { id: edge.clone() });
    assert_eq!(title, "azworkspace-networks-sheet-add");
    let candidates = m.ws.workspace.network_candidates(&edge);
    assert!(candidates.iter().any(|c| c.server == added.id && !c.ready));
    assert!(candidates.iter().any(|c| c.ready));
    for (i, candidate) in candidates.iter().enumerate() {
        assert!(has_id(&dom, &format!("workspace-network-candidate-{i}")));
        let button_id = if candidate.ready { format!("workspace-network-add-{i}") } else { format!("workspace-network-install-{i}") };
        assert!(has_id(&dom, &button_id), "{button_id}");
    }
    assert!(!has_id(&dom, "workspace-network-add-none"));
    assert!(said_on(&dom).contains("Fresh VM"));
}

#[test]
fn a_network_that_every_server_is_in_has_nothing_to_add() {
    let _words = crate::l10n::in_english();
    let m = manager(Section::Runners);
    let id = network(&m.ws, "main", NetworkKind::Runners);
    let (_, dom) = sheet(&m.ws, &app(), &NetworkSheet::AddServer { id: id.clone() });
    let rest = m.ws.workspace.network_candidates(&id).len();
    assert_eq!(has_id(&dom, "workspace-network-add-none"), rest == 0);
}

#[test]
fn the_question_before_a_server_leaves_names_both_and_shows_the_command() {
    let _words = crate::l10n::in_english();
    let m = manager(Section::Pages);
    let main = network(&m.ws, "main", NetworkKind::Pages);
    let server = m.ws.workspace.network(&main).expect("the network").members[0].clone();
    let (title, dom) = sheet(&m.ws, &app(), &NetworkSheet::RemoveServer { id: main, server });
    assert_eq!(title, "azworkspace-networks-sheet-remove");
    assert_ids(&dom, &["workspace-network-remove-go", "workspace-network-remove-command", "workspace-sheet-cancel"], &[]);
    let said = said_on(&dom);
    assert!(said.contains("Pages VM 1") && said.contains("main"), "{said}");
    assert!(said.contains("azproxy network remove main pages-vm-1"), "{said}");
}

#[test]
fn the_sheet_of_one_network_has_the_card_and_a_close_button() {
    let _words = crate::l10n::in_english();
    let m = manager(Section::Pages);
    let main = network(&m.ws, "main", NetworkKind::Pages);
    let (title, dom) = sheet(&m.ws, &app(), &NetworkSheet::Network { id: main });
    assert_eq!(title, "azworkspace-networks-sheet-network");
    assert_ids(&dom, &["workspace-network-detail", "workspace-sheet-close"], &[]);
}

#[test]
fn a_page_shows_a_chip_for_each_network_from_the_second_on() {
    let _words = crate::l10n::in_english();
    let m = manager(Section::Pages);
    let company = m.ws.workspace.pages.list.iter().find(|p| p.name == "Company site").expect("the page");
    let rows = served_by(&m.ws, &app(), company).expect("networks");
    let dom = pieces::column("", rows);
    assert_ids(&dom, &["workspace-page-network-0", "workspace-page-network-1"], &["workspace-page-network-2"]);
    assert!(said_on(&dom).contains("Served by"));
}

#[test]
fn a_page_with_one_network_shows_one_switch_with_the_names_of_the_servers() {
    let _words = crate::l10n::in_english();
    let mut m = manager(Section::Pages);
    m.ws.workspace.networks.list.retain(|n| n.name != "edge");
    let company = m.ws.workspace.pages.list.iter().find(|p| p.name == "Company site").expect("the page");
    let rows = served_by(&m.ws, &app(), company).expect("a network");
    let dom = pieces::column("", rows);
    assert_ids(&dom, &["workspace-page-network-0"], &["workspace-page-network-1"]);
    let said = said_on(&dom);
    assert!(said.contains("Pages VM 1") && said.contains("Pages VM 2"), "{said}");
}

#[test]
fn a_workspace_without_networks_leaves_the_page_to_the_old_switches() {
    let _words = crate::l10n::in_english();
    let m = {
        let (config, _) = AzlinConfig::parse("{}");
        let mut m = Manager::for_test(PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json"), config.updates);
        m.ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), sample_with_pages(), Limits::default(), Services::sample(), None);
        m
    };
    let company = m.ws.workspace.pages.list.iter().find(|p| p.name == "Company site").expect("the page");
    assert!(served_by(&m.ws, &app(), company).is_none());
}

#[test]
fn the_tag_of_a_network_has_its_name() {
    let _words = crate::l10n::in_english();
    assert!(said_on(&ws_networks_ui::name_tag("edge")).contains("edge"));
}

/// How much memory the websites may take is on the page of a server, one row for each of its networks.
#[test]
fn a_server_with_websites_has_the_memory_of_its_networks() {
    let _words = crate::l10n::in_english();
    let m = manager(Section::Servers);
    let id = network(&m.ws, "main", NetworkKind::Pages);
    let member = m.ws.workspace.network(&id).and_then(|network| network.members.first().cloned()).expect("a server");
    let of = |id: &str| Dom::create_div().with_children(DomVec::from_vec(memory_of(&m.ws, &app(), m.ws.workspace.server(id).expect("the server"))));
    assert_ids(&of(&member), &["workspace-server-memory-row-0", "workspace-server-memory-0"], &[]);
    let mail = m.ws.workspace.servers.iter().find(|server| m.ws.workspace.networks_of_server(&server.id).is_empty()).map(|server| server.id.clone()).expect("a server in no network");
    assert_ids(&of(&mail), &[], &["workspace-server-memory-row-0"]);
}
