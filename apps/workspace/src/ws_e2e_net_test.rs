use azworkspace_core::{admin_model::Workspace, limits::Limits};

use super::*;
use crate::{ws::Services, ws_nav::View};

fn window() -> Ws {
    Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), Workspace::default(), Limits::default(), Services::sample(), None)
}

fn state(ws: &Ws) -> serde_json::Value {
    serde_json::from_str(&crate::ws_e2e::state_json(ws)).expect("the state is JSON")
}

#[test]
fn every_scene_of_the_networks_is_in_the_list_of_all_scenes_and_can_be_shown() {
    for &name in SCENES {
        assert!(crate::ws_e2e::SCENES.contains(&name), "{name} is in the list of the scenes");
        let mut ws = window();
        assert_eq!(crate::ws_e2e::scene(&mut ws, name), Ok(()), "{name}");
    }
    assert!(!is_scene("pages"));
    assert!(scene(&mut window(), "pages").is_err());
}

#[test]
fn no_scene_name_is_there_twice() {
    let all = crate::ws_e2e::SCENES;
    for (at, name) in all.iter().enumerate() {
        assert!(!all[..at].contains(name), "{name} is in the list twice");
    }
}

#[test]
fn the_scenes_of_the_pages_are_on_the_pages_section_with_the_company_site_open() {
    for name in ["net-pages", "net-page-detail", "net-sheet-deploy", "net-sheet-folder-pages", "net-sheet-folder-new", "net-sheet-folder-wordpress", "net-sheet-rollout", "net-sheet-rollback", "net-sheet-preview", "net-sheet-preview-links", "net-networks", "net-sheet-network-new", "net-sheet-network-add"] {
        let mut ws = window();
        scene(&mut ws, name).expect("a scene");
        let section = if ["net-networks", "net-sheet-network-new", "net-sheet-network-add"].contains(&name) { "servers" } else { "pages" };
        assert_eq!(state(&ws)["section"], section, "{name}");
        assert_eq!(state(&ws)["networks"], 3, "{name}: two networks of pages and the mesh");
    }
    let mut ws = window();
    scene(&mut ws, "net-pages").expect("a scene");
    assert_eq!(crate::ws_host_pages::page_name(&ws, &crate::ws_host_pages::open_page(&ws).expect("a page")), "Company site");
}

#[test]
fn the_scenes_with_a_sheet_open_the_sheet_the_state_op_names() {
    for (name, sheet) in [
        ("net-pages", "none"),
        ("net-sheet-deploy", "deploy"),
        ("net-sheet-folder-pages", "deploy-into"),
        ("net-sheet-folder-new", "page-add-for"),
        ("net-sheet-folder-wordpress", "new-site"),
        ("net-sheet-rollout", "rollout"),
        ("net-sheet-rollback", "rollback"),
        ("net-sheet-preview", "preview"),
        ("net-sheet-preview-links", "preview-links"),
        ("net-networks", "none"),
        ("net-sheet-network-new", "network-new"),
        ("net-sheet-network-add", "network-add-server"),
        ("net-server-programs", "none"),
        ("net-sheet-install", "install"),
        ("net-sheet-install-failed", "install"),
        ("net-runners", "none"),
        ("net-sheet-request", "mesh-request"),
    ] {
        let mut ws = window();
        scene(&mut ws, name).expect("a scene");
        assert_eq!(state(&ws)["sheet"], sheet, "{name}");
    }
}

#[test]
fn the_networks_scenes_show_the_tab_of_the_networks() {
    for name in ["net-networks", "net-sheet-network-new", "net-sheet-network-add"] {
        let mut ws = window();
        scene(&mut ws, name).expect("a scene");
        assert_eq!(ws.view(), View::Networks, "{name}");
        assert_eq!(state(&ws)["view"], "networks");
    }
}

#[test]
fn the_form_of_a_new_network_has_a_name_typed() {
    let mut ws = window();
    scene(&mut ws, "net-sheet-network-new").expect("a scene");
    assert_eq!(ws.networks_ui.drafts.name, "edge-2");
}

#[test]
fn the_preview_scene_shows_a_link_that_is_made_up_and_only_in_memory() {
    let mut ws = window();
    scene(&mut ws, "net-sheet-preview-links").expect("a scene");
    assert_eq!(ws.deploy_ui.shown.len(), 1);
    assert!(ws.deploy_ui.shown[0].url.starts_with("https://www.example.org/?azp-preview=sample-"));
    assert!(!serde_json::to_string(&ws.workspace).expect("the file").contains("azp-preview"));
}

#[test]
fn the_server_scenes_have_a_server_without_a_program_open_and_the_install_ends_the_way_the_name_says() {
    let mut ws = window();
    scene(&mut ws, "net-server-programs").expect("a scene");
    assert_eq!(state(&ws)["section"], "servers");
    let server = ws.server_open.clone().expect("a server is open");
    assert!(!ws.workspace.has_program(&server, azworkspace_core::installs::Program::Azproxy));
    let mut ws = window();
    scene(&mut ws, "net-sheet-install").expect("a scene");
    let run = ws.programs_ui.run.as_ref().expect("the run");
    assert!(matches!(run.ended, Some(Ok(_))));
    assert!(ws.workspace.has_program(&run.server, azworkspace_core::installs::Program::Azproxy));
    let mut ws = window();
    scene(&mut ws, "net-sheet-install-failed").expect("a scene");
    let run = ws.programs_ui.run.as_ref().expect("the run");
    assert_eq!(run.failed_at, Some(3));
    assert!(!ws.workspace.has_program(&run.server, azworkspace_core::installs::Program::Azproxy));
}

#[test]
fn the_runner_scenes_have_the_machines_and_the_request_that_waits() {
    let mut ws = window();
    scene(&mut ws, "net-runners").expect("a scene");
    assert_eq!(state(&ws)["section"], "runners");
    assert_eq!(state(&ws)["mesh_requests"], 1);
    assert_eq!(ws.mesh_ui.machines.len(), 5);
    let mut ws = window();
    scene(&mut ws, "net-sheet-request").expect("a scene");
    assert_eq!(ws.sheet, crate::ws::Sheet::Mesh(crate::ws_mesh::MeshSheet::Request { id: "req-1".to_string() }));
}

#[test]
fn a_scene_of_the_networks_writes_nothing_and_holds_a_stand_in_world() {
    let mut ws = window();
    scene(&mut ws, "net-pages").expect("a scene");
    assert!(ws.services.backends.pages.is_sample());
    assert!(ws.services.backends.mesh.is_sample());
    assert!(ws.services.backends.install.is_sample());
}
