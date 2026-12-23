use std::path::PathBuf;

use azul_appkit::azlin_config::AzlinConfig;
use azworkspace_core::{admin_model::Workspace, limits::Limits};

use super::*;
use crate::{
    has_id,
    ws::Services,
    ws_e2e::press,
    ws_e2e_vm::{confirmation_of, offers_of, order_only, start},
    ws_vm_fakes::Lose,
};

fn app() -> RefAny {
    RefAny::new(())
}

/// A window on "Order server" (the scene's own folder, named by the test).
fn manager(name: &str, role: Role) -> Manager {
    let (config, _) = AzlinConfig::parse("{}");
    let mut m = Manager::for_test(PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json"), config.updates);
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), Workspace::default(), Limits::default(), Services::sample(), None);
    start(&mut ws, &format!("test-page-{name}"), role);
    m.ws = ws;
    m
}

#[test]
fn the_list_has_every_provider_with_two_lights_and_a_question_mark_for_each() {
    let _words = crate::l10n::in_english();
    for role in [Role::Mail, Role::Pages, Role::Runner] {
        let m = manager("list", role);
        let dom = page(&m, &app());
        assert!(has_id(&dom, "workspace-page-order"));
        for id in ["workspace-order-role-mail", "workspace-order-role-pages", "workspace-order-role-runner"] {
            assert!(has_id(&dom, id), "{id}");
        }
        for line in list::lines(role, &m.ws.vm.offers) {
            let entry = line.entry.id;
            for id in [format!("workspace-order-provider-{entry}"), format!("workspace-order-help-{entry}-in"), format!("workspace-order-help-{entry}-out")] {
                assert!(has_id(&dom, &id), "{role:?}: {id}");
            }
            // only a provider the app orders from has a button to go on
            assert_eq!(has_id(&dom, &format!("workspace-order-pick-{entry}")), line.can_order(), "{role:?}: {entry}");
        }
    }
}

#[test]
fn a_provider_that_is_only_compared_has_no_button_to_order() {
    let _words = crate::l10n::in_english();
    let m = manager("facts", Role::Mail);
    let lines = list::lines(Role::Mail, &m.ws.vm.offers);
    assert!(lines.iter().any(|line| !line.can_order()), "the list keeps providers the app does not order from, to compare");
    assert!(lines.iter().any(|line| line.can_order()));
}

#[test]
fn the_offers_of_one_provider_have_a_choose_button_each_and_the_way_back() {
    let _words = crate::l10n::in_english();
    let mut m = manager("offers", Role::Mail);
    offers_of(&mut m.ws, ProviderId::Hetzner);
    let dom = page(&m, &app());
    for id in ["workspace-order-back", "workspace-order-forget", "workspace-order-reload", "workspace-order-hide-out", "workspace-order-europe", "workspace-order-sort-cheapest", "workspace-order-sort-place", "workspace-order-choose-0", "workspace-order-offer-0"] {
        assert!(has_id(&dom, id), "{id}");
    }
    assert!(!has_id(&dom, "workspace-order-no-offers"));
    assert!(!has_id(&dom, "workspace-order-sending"));
}

#[test]
fn a_filter_that_leaves_nothing_says_there_are_no_offers() {
    let _words = crate::l10n::in_english();
    let mut m = manager("no-offers", Role::Mail);
    offers_of(&mut m.ws, ProviderId::Hetzner);
    m.ws.vm.wish.min_memory_mb = u32::MAX;
    let dom = page(&m, &app());
    assert!(has_id(&dom, "workspace-order-no-offers"));
    assert!(!has_id(&dom, "workspace-order-choose-0"));
}

#[test]
fn the_token_step_has_one_field_for_the_token_and_one_button() {
    let _words = crate::l10n::in_english();
    let mut m = manager("token", Role::Mail);
    press(&mut m.ws, Act::Vm(VmAct::Provider(ProviderId::Hetzner)));
    let dom = page(&m, &app());
    for id in ["workspace-order-token", "workspace-order-token-go", "workspace-order-back"] {
        assert!(has_id(&dom, id), "{id}");
    }
    assert!(!has_id(&dom, "workspace-order-choose-0"));
}

#[test]
fn the_guided_path_has_the_places_the_plans_of_one_place_the_key_the_address_and_the_watch() {
    let _words = crate::l10n::in_english();
    let mut m = manager("guided", Role::Mail);
    press(&mut m.ws, Act::Vm(VmAct::Provider(ProviderId::BuyVm)));
    let dom = page(&m, &app());
    for region in guided::BUYVM_REGIONS.iter() {
        assert!(has_id(&dom, &format!("workspace-order-region-{}", region.id)), "{}", region.id);
    }
    for plan in guided::BUYVM_PLANS.iter() {
        assert_eq!(has_id(&dom, &format!("workspace-order-shop-{}", plan.pid)), plan.region == m.ws.vm.region, "plan {}", plan.pid);
    }
    for id in ["workspace-order-public-key", "workspace-order-copy-key", "workspace-order-address", "workspace-order-address-go", "workspace-order-watch", "workspace-order-back"] {
        assert!(has_id(&dom, id), "{id}");
    }
}

#[test]
fn the_guided_path_waits_for_the_key_and_shows_no_key_before_it_is_made() {
    let _words = crate::l10n::in_english();
    let mut m = manager("guided-wait", Role::Mail);
    m.ws.vm.step = Step::Guided;
    let dom = page(&m, &app());
    assert!(!has_id(&dom, "workspace-order-public-key"));
    assert!(has_id(&dom, "workspace-order-address-go"));
}

#[test]
fn an_order_that_is_sent_is_a_card_at_the_top_and_the_confirmation_is_not_on_the_page() {
    let _words = crate::l10n::in_english();
    let mut m = manager("sending", Role::Mail);
    m.ws.vm.sending = true;
    let dom = page(&m, &app());
    assert!(has_id(&dom, "workspace-order-sending"));
    assert!(!has_id(&dom, "workspace-order-confirm"), "the one button that orders is on the sheet, not on the page");
}

#[test]
fn an_order_that_waits_says_it_is_waiting_and_has_no_button_to_dismiss_or_look() {
    let _words = crate::l10n::in_english();
    let mut m = manager("waiting", Role::Mail);
    confirmation_of(&mut m.ws, ProviderId::Hetzner);
    let _left = order_only(&mut m.ws);
    let seq = m.ws.vm.made[0].seq;
    let dom = page(&m, &app());
    assert!(has_id(&dom, &format!("workspace-order-made-{seq}")));
    assert!(!has_id(&dom, "workspace-order-look"));
    assert!(!has_id(&dom, "workspace-order-dismiss"));
    assert!(!has_id(&dom, "workspace-order-confirm"));
}

#[test]
fn an_order_with_an_unknown_end_can_be_looked_at_again_and_dismissed() {
    let _words = crate::l10n::in_english();
    let mut m = manager("unknown", Role::Mail);
    confirmation_of(&mut m.ws, ProviderId::Hetzner);
    m.ws.services.vm.world.as_ref().expect("a sample web").lose_next_create(Lose::Before);
    let _left = order_only(&mut m.ws);
    let seq = m.ws.vm.made[0].seq;
    let dom = page(&m, &app());
    for id in [format!("workspace-order-made-{seq}"), "workspace-order-look".to_string(), "workspace-order-dismiss".to_string()] {
        assert!(has_id(&dom, &id), "{id}");
    }
}

#[test]
fn a_server_that_is_ready_has_a_button_to_open_it_among_the_servers() {
    let _words = crate::l10n::in_english();
    let mut m = manager("ready", Role::Mail);
    confirmation_of(&mut m.ws, ProviderId::Hetzner);
    let words = m.ws.vm.confirm.as_ref().expect("an order").shown();
    press(&mut m.ws, Act::Vm(VmAct::Order(words)));
    let dom = page(&m, &app());
    assert!(has_id(&dom, "workspace-order-open-server"));
    assert!(!has_id(&dom, "workspace-order-set-up"));
    // it costs money until it is ended: the way is on its card
    let seq = m.ws.vm.made.last().expect("an order").seq;
    assert!(has_id(&dom, &format!("workspace-order-end-{seq}")));
    assert!(!has_id(&dom, "workspace-order-cancel-at"));
}

#[test]
fn on_a_phone_the_page_has_the_same_buttons() {
    let _words = crate::l10n::in_english();
    let mut m = manager("phone", Role::Mail);
    m.ws.phone = true;
    let dom = page(&m, &app());
    assert!(has_id(&dom, "workspace-page-order"));
    for line in list::lines(Role::Mail, &m.ws.vm.offers) {
        assert!(has_id(&dom, &format!("workspace-order-help-{}-in", line.entry.id)));
    }
}
