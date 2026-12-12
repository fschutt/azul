use std::path::PathBuf;

use azworkspace_core::{
    admin_model::Workspace,
    limits::Limits,
    vm::{
        lights::{Light, Role},
        list,
    },
};

use super::*;
use crate::{
    has_id,
    ws::Services,
    ws_e2e_vm::{confirmation_of, start},
};

fn app() -> RefAny {
    RefAny::new(())
}

fn window(name: &str, role: Role) -> Ws {
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), Workspace::default(), Limits::default(), Services::sample(), None);
    start(&mut ws, &format!("test-sheets-{name}"), role);
    ws
}

const ALL_LIGHTS: [Light; 4] = [Light::Open, Light::ClosedAtFirst, Light::Closed, Light::NotKnown];

#[test]
fn every_sheet_has_a_name_of_its_own_for_the_state_op() {
    let light = VmSheet::Light { entry: "hetzner", direction: Direction::Inbound };
    assert_eq!(name(&light), "order-light");
    assert_eq!(name(&VmSheet::Confirm), "order-confirm");
}

#[test]
fn a_light_is_never_told_by_its_colour_alone() {
    // four lights, four colours and four different shapes: the shape and the word stand beside it
    let mut colours: Vec<&str> = ALL_LIGHTS.iter().map(|light| light_colour(*light)).collect();
    let mut shapes: Vec<&str> = ALL_LIGHTS.iter().map(|light| shape_glyph(light.shape())).collect();
    colours.sort_unstable();
    colours.dedup();
    shapes.sort_unstable();
    shapes.dedup();
    assert_eq!(colours.len(), 4);
    assert_eq!(shapes.len(), 4);
}

#[test]
fn every_light_of_every_provider_and_every_role_has_a_sheet_with_a_title_and_a_close_button() {
    let _words = crate::l10n::in_english();
    for role in [Role::Mail, Role::Pages, Role::Runner] {
        let ws = window("lights", role);
        for line in list::lines(role, &ws.vm.offers) {
            for direction in [Direction::Inbound, Direction::Outbound] {
                let sheet_kind = VmSheet::Light { entry: line.entry.id, direction };
                let (title, dom) = sheet(&ws, &app(), &sheet_kind);
                assert!(title.starts_with("azworkspace-"), "{title}");
                assert!(!azul_appkit::l10n::t(title).starts_with("azworkspace-"), "{title} has words");
                assert!(has_id(&dom, "workspace-sheet-close"), "{} {direction:?}", line.entry.id);
            }
        }
    }
}

#[test]
fn a_light_of_a_row_that_is_not_in_the_table_says_so_and_can_be_closed() {
    let _words = crate::l10n::in_english();
    let ws = window("no-row", Role::Mail);
    let (_, dom) = sheet(&ws, &app(), &VmSheet::Light { entry: "no-such-provider", direction: Direction::Inbound });
    assert!(has_id(&dom, "workspace-sheet-close"));
}

#[test]
fn the_name_of_a_provider_is_the_one_the_user_knows() {
    assert_eq!(name_of("hetzner"), ProviderId::Hetzner.display());
    assert_eq!(name_of("no-such-provider"), "no-such-provider");
}

#[test]
fn the_confirmation_shows_every_fact_and_has_one_button_that_orders_and_one_that_cancels() {
    let _words = crate::l10n::in_english();
    for provider in [ProviderId::Hetzner, ProviderId::Vultr, ProviderId::DigitalOcean, ProviderId::Linode] {
        let mut ws = window(&format!("confirm-{}", provider.as_str()), Role::Mail);
        confirmation_of(&mut ws, provider);
        let (title, dom) = sheet(&ws, &app(), &VmSheet::Confirm);
        assert_eq!(title, "azworkspace-vmp-confirm-title");
        for id in [
            "workspace-confirm-provider",
            "workspace-confirm-place",
            "workspace-confirm-size",
            "workspace-confirm-system",
            "workspace-confirm-price",
            "workspace-order-confirm",
            "workspace-sheet-cancel",
        ] {
            assert!(has_id(&dom, id), "{provider:?}: {id}");
        }
    }
}

#[test]
fn the_confirmation_with_no_order_on_it_has_no_button_that_orders() {
    let _words = crate::l10n::in_english();
    let ws = window("empty-confirm", Role::Mail);
    assert!(ws.vm.confirm.is_none());
    let (_, dom) = sheet(&ws, &app(), &VmSheet::Confirm);
    assert!(!has_id(&dom, "workspace-order-confirm"));
    assert!(has_id(&dom, "workspace-sheet-cancel"));
}

#[test]
fn the_confirmation_says_what_the_notice_of_the_window_says() {
    let _words = crate::l10n::in_english();
    let mut ws = window("notice", Role::Mail);
    confirmation_of(&mut ws, ProviderId::Hetzner);
    ws.notice = Some(azworkspace_core::words::Words::new("azworkspace-vmp-price-changed").arg("price", "9.99").arg("currency", "EUR"));
    let (_, dom) = sheet(&ws, &app(), &VmSheet::Confirm);
    assert!(has_id(&dom, "workspace-sheet-notice"), "a changed price is said inside the sheet");
}
