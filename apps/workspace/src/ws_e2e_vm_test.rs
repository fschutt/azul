use azworkspace_core::{admin_model::Workspace, limits::Limits};

use super::*;
use crate::ws::{Services, Sheet};

fn window() -> Ws {
    Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), Workspace::default(), Limits::default(), Services::sample(), None)
}

fn shown(name: &str) -> Ws {
    let mut ws = window();
    assert_eq!(scene(&mut ws, name), Ok(()), "{name}");
    ws
}

fn state(ws: &Ws) -> serde_json::Value {
    serde_json::from_str(&crate::ws_e2e::state_json(ws)).expect("the state is JSON")
}

#[test]
fn every_scene_is_once_in_the_list_of_all_scenes_and_can_be_shown() {
    for &name in SCENES {
        assert_eq!(crate::ws_e2e::SCENES.iter().filter(|n| **n == name).count(), 1, "{name}");
        let mut ws = window();
        assert_eq!(crate::ws_e2e::scene(&mut ws, name), Ok(()), "{name}");
        assert_eq!(ws.section, Section::Servers, "{name}");
        assert!(ws.notice.is_none(), "{name}: {:?}", ws.notice);
    }
    assert!(!is_scene("servers"));
    assert!(scene(&mut window(), "servers").is_err());
}

#[test]
fn the_scenes_stand_on_the_step_and_the_place_their_names_say() {
    for (name, step, place) in [
        ("order", "vendors", "none"),
        ("order-pages", "vendors", "none"),
        ("order-vendor", "make", "hetzner"),
        ("order-vendor-mails-password", "make", "netcup"),
        ("order-own", "address", "own"),
        ("order-address", "address", "hetzner"),
        ("order-address-password", "address", "netcup"),
        ("order-check", "check", "hetzner"),
        ("order-done", "check", "hetzner"),
    ] {
        let ws = shown(name);
        let state = state(&ws);
        assert_eq!((state["order_step"].as_str(), state["order_place"].as_str()), (Some(step), Some(place)), "{name}");
        assert_eq!(ws.flows.shown(), Some(crate::ws_flow::Flow::Server), "{name}");
        assert_eq!(state["order_added"], step == "check", "{name}");
    }
}

#[test]
fn the_scenes_for_pages_and_for_mail_differ_in_what_the_server_is_for() {
    assert_eq!(state(&shown("order"))["order_role"], "mail");
    assert_eq!(state(&shown("order-pages"))["order_role"], "pages");
}

#[test]
fn the_sheet_scenes_open_the_sheet_the_state_op_names() {
    for (name, sheet) in [("sheet-order-light", "order-light"), ("sheet-order-end", "order-end"), ("sheet-order-end-by-hand", "order-end"), ("order-check", "host-key"), ("order-done", "none")] {
        assert_eq!(state(&shown(name))["sheet"], sheet, "{name}");
    }
}

#[test]
fn no_scene_asks_a_provider_and_none_leaves_a_token_or_a_private_key_in_a_file() {
    for &name in SCENES {
        let ws = shown(name);
        for provider in [ProviderId::Hetzner, ProviderId::Vultr, ProviderId::DigitalOcean, ProviderId::Linode] {
            assert!(sim_of(&ws, provider).expect("a simulator").calls().is_empty(), "{name}: {provider:?}");
        }
        let mut stack = vec![ws.dir.clone()];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else {
                    let text = String::from_utf8_lossy(&std::fs::read(&path).unwrap_or_default()).to_string();
                    assert!(!text.contains(azworkspace_testbeds::vm_sim::TOKEN) && !text.contains("PRIVATE KEY"), "{name}: {}", path.display());
                }
            }
        }
    }
}

#[test]
fn the_scene_of_the_earlier_servers_has_one_the_app_can_end_and_one_only_the_person_can() {
    let ws = shown("order-earlier");
    assert_eq!((ws.vm.made.len(), ws.flows.shown(), ws.sheet == Sheet::None), (2, None, true));
    assert_eq!(crate::ws_vm_page::shown_orders(&ws).iter().map(|intent| intent.seq).collect::<Vec<_>>(), [2], "the first one has a row");
}
