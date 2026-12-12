use azul_storage::transport::Method;
use azworkspace_core::{admin_model::Workspace, limits::Limits};
use azworkspace_testbeds::vm_sim::Dialect;

use super::*;
use crate::ws::Services;

fn window() -> Ws {
    Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), Workspace::default(), Limits::default(), Services::sample(), None)
}

fn state(ws: &Ws) -> serde_json::Value {
    serde_json::from_str(&crate::ws_e2e::state_json(ws)).expect("the state is JSON")
}

#[test]
fn the_lost_before_scene_has_a_closed_order_and_no_server_at_the_provider() {
    let mut ws = window();
    scene(&mut ws, "order-lost-before").expect("a scene");
    let state = state(&ws);
    assert_eq!(state["order_step"], "offers");
    assert_eq!(state["order_made"], 1);
    assert_eq!(state["notice"], "azworkspace-vmp-dismissed");
    assert!(ws_vm_picker::open_order(&ws).is_none(), "the order is closed");
    let sim = sim_of(&ws, ProviderId::Hetzner).expect("a simulator");
    assert_eq!(sim.servers_made(), 0, "the call never reached the provider");
}

#[test]
fn the_lost_before_scene_leaves_no_call_that_makes_a_server_at_the_provider() {
    let mut ws = window();
    scene(&mut ws, "order-lost-before").expect("a scene");
    let sim = sim_of(&ws, ProviderId::Hetzner).expect("a simulator");
    let creates = sim.calls().iter().filter(|(method, path)| *method == Method::Post && path.ends_with(Dialect::Hetzner.create_path())).count();
    assert_eq!(creates, 0, "a lost call is not sent again");
}

#[test]
fn the_stock_scene_says_which_plan_is_back_and_adds_nothing_to_a_cart() {
    let mut ws = window();
    scene(&mut ws, "order-guided-stock").expect("a scene");
    let state = state(&ws);
    assert_eq!(state["order_step"], "guided");
    assert_eq!(state["notice"], "azworkspace-vm-watch-in-stock");
    let shop = ws.services.vm.world.as_ref().expect("a sample web").shop().clone();
    assert!(!shop.requests().is_empty(), "the order page was looked at");
    assert_eq!(shop.cart_adds(), 0);
}

#[test]
fn the_stock_scene_is_shown_twice_with_a_shop_of_its_own() {
    let mut ws = window();
    scene(&mut ws, "order-guided-stock").expect("a scene");
    let first = ws.services.vm.world.as_ref().expect("a sample web").shop().requests().len();
    scene(&mut ws, "order-guided-stock").expect("a scene");
    let second = ws.services.vm.world.as_ref().expect("a sample web").shop().requests().len();
    assert_eq!(first, second, "a scene starts over with a new web");
}
