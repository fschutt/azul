use std::path::PathBuf;

use azworkspace_core::{
    admin_model::Workspace,
    limits::Limits,
    vm::{
        lights::{Light, Role},
        vendors::VENDORS,
    },
};

use super::*;
use crate::{
    has_id,
    ws::Services,
    ws_e2e_vm::start,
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
    assert_eq!(name(&VmSheet::End { seq: 1 }), "order-end");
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
fn every_light_of_every_vendor_and_every_role_has_a_sheet_with_a_title_and_a_close_button() {
    let _words = crate::l10n::in_english();
    for role in [Role::Mail, Role::Pages, Role::Runner] {
        let ws = window("lights", role);
        for vendor in &VENDORS {
            for direction in [Direction::Inbound, Direction::Outbound] {
                let sheet_kind = VmSheet::Light { entry: vendor.id, direction };
                let (title, dom) = sheet(&ws, &app(), &sheet_kind);
                assert!(title.starts_with("azworkspace-"), "{title}");
                assert!(!azul_appkit::l10n::t(title).starts_with("azworkspace-"), "{title} has words");
                assert!(has_id(&dom, "workspace-sheet-close"), "{} {direction:?}", vendor.id);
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
