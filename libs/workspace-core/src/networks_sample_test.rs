use super::*;
use crate::pages_net::Agreement;

#[test]
fn the_sample_has_two_networks_of_pages_servers_and_a_mesh() {
    let ws = sample_with_networks();
    let pages: Vec<(&str, usize)> = ws.networks_of_kind(NetworkKind::Pages).iter().map(|n| (n.name.as_str(), n.members.len())).collect();
    assert_eq!(pages, vec![("main", 2), ("edge", 1)]);
    assert!(ws.networks_shown(NetworkKind::Pages), "two networks: the screens show them");
    let mesh = ws.networks_of_kind(NetworkKind::Runners);
    assert_eq!(mesh.len(), 1);
    assert_eq!(mesh[0].name, "main");
    assert!(!ws.networks_shown(NetworkKind::Runners), "one network: hidden");
    assert!(!mesh[0].members.is_empty());
}

#[test]
fn every_server_of_a_network_has_its_program_and_every_pages_vm_and_runner_has_a_host_key() {
    let ws = sample_with_networks();
    for network in &ws.networks.list {
        for member in &network.members {
            assert!(ws.has_program(member, network.kind.program()), "{} has no {}", member, network.kind.program().bin());
        }
    }
    for server in ws.pages_vm_servers() {
        assert!(server.host_key.is_some());
    }
    assert_eq!(ws.program_name(&ws.pages_vm_servers()[0].id, Program::Azproxy), "pages-vm-1");
}

#[test]
fn the_company_site_rolls_out_a_staged_version_and_one_machine_does_not_agree() {
    let (ws, _) = sample_world();
    let rows = ws.page_rows(day_of(SAMPLE_SECONDS));
    let company = rows.iter().find(|r| r.name == "Company site").expect("the company site");
    assert_eq!(company.networks, vec!["main".to_string()]);
    assert_eq!(company.rollout, Some(("v5".to_string(), 25)));
    assert!(company.staged.contains(&"v5".to_string()));
    assert_eq!(company.live.as_deref(), Some("v4"));
    assert_eq!(company.agree.key, "azworkspace-pages-agree-differs");
    assert_eq!(company.agree_level, crate::checks::Level::Warn);
    let page = ws.pages.list.iter().find(|p| p.name == "Company site").expect("the page");
    assert!(matches!(ws.page_agreement(page), Agreement::Differs { agree: 1, total: 2, ref odd } if odd == &vec!["pages-vm-2".to_string()]));
    assert_eq!(page.live_previews(SAMPLE_SECONDS).len(), 1, "one preview in force");
    assert_eq!(page.history.len(), 1);
}

#[test]
fn the_other_pages_agree() {
    let (ws, _) = sample_world();
    for page in ws.pages.list.iter().filter(|p| p.name != "Company site" && !p.networks.is_empty()) {
        assert!(matches!(ws.page_agreement(page), Agreement::All { .. }), "{}", page.name);
    }
}

#[test]
fn the_pages_of_the_sample_are_hosted_by_their_networks() {
    let ws = sample_with_networks();
    let main = ws.networks_of_kind(NetworkKind::Pages)[0].id.clone();
    let edge = ws.networks_of_kind(NetworkKind::Pages)[1].id.clone();
    let on = |network: &str| -> Vec<String> { ws.pages_on_network(network).iter().map(|p| p.name.clone()).collect() };
    assert_eq!(on(&main), vec!["Company site".to_string(), "Documentation".to_string()]);
    assert_eq!(on(&edge), vec!["Press kit".to_string()]);
}

#[test]
fn the_machines_of_the_sample_hold_what_the_workspace_says() {
    let (ws, machines) = sample_world();
    let main = machines.read_sites("main").expect("the sites");
    let hosts: Vec<&str> = main.iter().map(|s| s.host.as_str()).collect();
    assert_eq!(hosts, vec!["docs.example.org", "www.example.org"]);
    let site = machines.site_on("pages-vm-1", "www.example.org").expect("the site");
    assert_eq!((site.live, site.rollout), (Some(4), Some((5, 25))));
    let behind = machines.site_on("pages-vm-2", "www.example.org").expect("the site");
    assert_eq!((behind.live, behind.rollout), (Some(4), None));
    assert!(ws.pages.rev > 0);
}

#[test]
fn the_sample_is_the_same_every_time_and_survives_saving() {
    let (first, _) = sample_world();
    let (second, _) = sample_world();
    assert_eq!(first, second);
    let text = serde_json::to_string(&first).expect("the file");
    let back: crate::admin_model::Workspace = serde_json::from_str(&text).expect("read again");
    assert_eq!(back, first);
}

#[test]
fn the_sample_holds_no_secret_and_only_documentation_addresses() {
    let (ws, _) = sample_world();
    let text = serde_json::to_string(&ws).expect("the file");
    assert!(!text.contains("azp-preview"));
    assert!(!text.contains("PRIVATE KEY"));
    assert!(text.contains("SAMPLE"), "the fingerprints say that they are made up");
}
