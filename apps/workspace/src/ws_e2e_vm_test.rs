use azworkspace_core::{admin_model::Workspace, limits::Limits};

use super::*;
use crate::ws::{Services, Sheet};

fn window() -> Ws {
    Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), Workspace::default(), Limits::default(), Services::sample(), None)
}

fn state(ws: &Ws) -> serde_json::Value {
    serde_json::from_str(&crate::ws_e2e::state_json(ws)).expect("the state is JSON")
}

#[test]
fn every_scene_of_get_a_server_is_in_the_list_of_all_scenes_and_can_be_shown() {
    for name in SCENES {
        assert!(crate::ws_e2e::SCENES.contains(&name), "{name} is in the list of the scenes");
        let mut ws = window();
        assert_eq!(crate::ws_e2e::scene(&mut ws, name), Ok(()), "{name}");
        assert_eq!(ws.section, Section::Servers, "{name}");
        assert_eq!(ws.view(), View::Order, "{name}");
    }
    assert!(!is_scene("servers"));
    assert!(scene(&mut window(), "servers").is_err());
}

#[test]
fn the_scene_names_are_each_in_the_list_once() {
    for name in SCENES {
        assert_eq!(crate::ws_e2e::SCENES.iter().filter(|n| **n == name).count(), 1, "{name}");
    }
}

#[test]
fn the_scenes_stand_on_the_step_their_names_say() {
    for (name, step) in [
        ("order", "list"),
        ("order-pages", "list"),
        ("order-offers", "offers"),
        ("order-token", "token"),
        ("order-guided", "guided"),
        ("order-waiting", "offers"),
        ("order-unknown", "offers"),
        ("order-ready", "offers"),
        ("sheet-order-light", "list"),
        ("sheet-order-confirm", "offers"),
        ("sheet-order-price-changed", "offers"),
    ] {
        let mut ws = window();
        scene(&mut ws, name).expect("a scene");
        assert_eq!(state(&ws)["order_step"], step, "{name}");
    }
}

#[test]
fn the_scenes_for_pages_and_for_mail_differ_in_what_the_server_is_for() {
    let mut ws = window();
    scene(&mut ws, "order").expect("a scene");
    assert_eq!(state(&ws)["order_role"], "mail");
    scene(&mut ws, "order-pages").expect("a scene");
    assert_eq!(state(&ws)["order_role"], "pages");
}

#[test]
fn the_offers_scene_has_the_offers_of_one_provider_and_a_kept_token() {
    let mut ws = window();
    scene(&mut ws, "order-offers").expect("a scene");
    assert!(state(&ws)["order_offers"].as_u64().is_some_and(|n| n > 0));
    assert!(azworkspace_core::vm::token::TokenVault::new(ws.services.keyring.as_ref()).load(ProviderId::Hetzner).expect("answers").is_some());
    assert!(ws.drafts.vm_token.is_empty(), "the token is not left in the field");
}

#[test]
fn the_sheet_scenes_open_the_sheet_the_state_op_names() {
    for (name, sheet) in [("sheet-order-light", "order-light"), ("sheet-order-confirm", "order-confirm"), ("sheet-order-price-changed", "order-confirm")] {
        let mut ws = window();
        scene(&mut ws, name).expect("a scene");
        assert_eq!(state(&ws)["sheet"], sheet, "{name}");
    }
}

#[test]
fn the_scene_with_the_new_price_shows_the_new_price_and_nothing_was_ordered() {
    let mut ws = window();
    scene(&mut ws, "sheet-order-price-changed").expect("a scene");
    assert_eq!(ws.vm.confirm.as_ref().map(|order| order.shown().price), Some("9.99".to_string()));
    assert_eq!(ws.notice.as_ref().map(|words| words.key.as_str()), Some("azworkspace-vmp-price-changed"));
    assert_eq!(state(&ws)["order_made"], 0);
    assert_eq!(sim_of(&ws, ProviderId::Hetzner).expect("a simulator").servers_made(), 0);
}

#[test]
fn the_confirmation_scene_has_made_nothing_yet() {
    let mut ws = window();
    scene(&mut ws, "sheet-order-confirm").expect("a scene");
    assert!(matches!(ws.sheet, Sheet::Vm(_)));
    assert_eq!(sim_of(&ws, ProviderId::Hetzner).expect("a simulator").servers_made(), 0);
    assert_eq!(state(&ws)["order_made"], 0);
}

#[test]
fn the_waiting_scene_has_one_order_the_app_is_waiting_for() {
    let mut ws = window();
    scene(&mut ws, "order-waiting").expect("a scene");
    let state = state(&ws);
    assert_eq!(state["order_made"], 1);
    assert_eq!(ws.vm.made[0].seq, 1, "the pictures name the first order #workspace-order-made-1");
    assert_eq!(state["order_following"], true);
    assert_eq!(state["order_sending"], false);
    assert!(open_order_of(&ws));
}

#[test]
fn the_unknown_scene_has_one_order_with_an_answer_that_was_lost_and_one_server_at_the_provider() {
    let mut ws = window();
    scene(&mut ws, "order-unknown").expect("a scene");
    let state = state(&ws);
    assert_eq!(state["order_made"], 1);
    assert_eq!(state["order_following"], false);
    assert!(ws.vm.said.is_some());
    assert!(open_order_of(&ws));
    assert_eq!(sim_of(&ws, ProviderId::Hetzner).expect("a simulator").servers_made(), 1);
}

fn open_order_of(ws: &Ws) -> bool {
    crate::ws_vm_picker::open_order(ws).is_some()
}

#[test]
fn the_ready_scene_has_the_server_among_the_servers_with_its_host_key_and_no_question() {
    // the order pins the server's key into known_hosts of the workspace folder: a folder it may write
    let dir = azul_storage::testing::TempDir::new("vm-order-ready");
    let mut ws = Ws::with(dir.path().to_path_buf(), Workspace::default(), Limits::default(), Services::sample(), None);
    scene(&mut ws, "order-ready").expect("a scene");
    let state = state(&ws);
    assert_eq!(state["order_made"], 1);
    assert!(!open_order_of(&ws));
    assert!(matches!(ws.sheet, Sheet::None), "the host key came with the order: nothing is asked, but the sheet is {:?}", ws.sheet);
    let intent = ws.vm.made[0].clone();
    let server = crate::ws_vm_picker::server_of(&ws, &intent).expect("the server");
    assert!(server.host_key.is_some() && !server.host_key_from_order, "the first session replaced the order's host key");
}

#[test]
fn the_guided_scene_has_a_key_made_and_no_server_ordered() {
    let mut ws = window();
    scene(&mut ws, "order-guided").expect("a scene");
    assert_eq!(state(&ws)["order_key"], true);
    for provider in [ProviderId::Hetzner, ProviderId::Vultr, ProviderId::DigitalOcean, ProviderId::Linode] {
        assert_eq!(sim_of(&ws, provider).expect("a simulator").servers_made(), 0);
    }
}

#[test]
fn a_scene_shown_twice_starts_over_and_makes_no_second_server() {
    let mut ws = window();
    scene(&mut ws, "order-ready").expect("a scene");
    scene(&mut ws, "order-ready").expect("a scene");
    assert_eq!(sim_of(&ws, ProviderId::Hetzner).expect("a simulator").servers_made(), 1, "each scene has a web of its own");
    assert_eq!(state(&ws)["order_made"], 1);
}

#[test]
fn no_scene_leaves_a_token_in_a_file() {
    for name in ["order-offers", "order-ready"] {
        let mut ws = window();
        scene(&mut ws, name).expect("a scene");
        let mut stack = vec![ws.dir.clone()];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else {
                    let text = String::from_utf8_lossy(&std::fs::read(&path).unwrap_or_default()).to_string();
                    assert!(!text.contains(crate::ws_vm_fakes::SAMPLE_VM_TOKEN), "{name}: {}", path.display());
                }
            }
        }
    }
}
