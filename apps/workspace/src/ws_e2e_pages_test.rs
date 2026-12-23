use azworkspace_core::{admin_model::Workspace, limits::Limits};

use super::*;
use crate::ws::Services;

fn window() -> Ws {
    Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), Workspace::default(), Limits::default(), Services::sample(), None)
}

fn state(ws: &Ws) -> serde_json::Value {
    serde_json::from_str(&crate::ws_e2e::state_json(ws)).expect("the state is JSON")
}

#[test]
fn every_scene_of_the_pages_is_in_the_list_of_all_scenes_and_can_be_shown() {
    for &name in SCENES {
        assert!(crate::ws_e2e::SCENES.contains(&name), "{name} is in the list of the scenes");
        let mut ws = window();
        assert_eq!(crate::ws_e2e::scene(&mut ws, name), Ok(()), "{name}");
        assert_eq!(ws.section, Section::Pages, "{name}");
    }
    assert!(!is_scene("runners"));
    assert!(scene(&mut window(), "runners").is_err());
}

#[test]
fn the_scenes_open_the_tab_their_names_say() {
    for (name, tab, view) in [("pages", 0, "pages"), ("pages-vms", 1, "pagesvms"), ("links", 2, "links")] {
        let mut ws = window();
        scene(&mut ws, name).expect("a scene");
        assert_eq!(ws.tab, tab, "{name}");
        let state = state(&ws);
        assert_eq!(state["view"], view, "{name}");
        assert_eq!(state["section"], "pages");
        assert_eq!(state["pages"], 6);
        assert_eq!(state["pages_vms"], 3);
    }
}

#[test]
fn the_pages_scene_has_the_company_site_open() {
    let mut ws = window();
    scene(&mut ws, "pages").expect("a scene");
    assert_eq!(crate::ws_host_pages::page_name(&ws, &crate::ws_host_pages::open_page(&ws).expect("a page")), "Company site");
}

#[test]
fn the_scenes_with_a_sheet_open_the_sheet_the_state_op_names() {
    for (name, sheet) in [
        ("page-detail", "page"),
        ("sheet-page-add", "page-add"),
        ("sheet-page-add-proxy", "page-add"),
        ("sheet-page-refused", "page-add"),
        ("sheet-page-address", "page-address"),
        ("sheet-page-link", "page-link"),
        ("sheet-page-link-refused", "page-link"),
        ("sheet-page-versions", "page-versions"),
        ("sheet-page-remove", "page-remove"),
        ("sheet-pages-vm-add", "add-server"),
    ] {
        let mut ws = window();
        scene(&mut ws, name).expect("a scene");
        assert_eq!(state(&ws)["sheet"], sheet, "{name}");
    }
}

#[test]
fn the_refused_scenes_show_the_words_of_the_model_and_add_nothing() {
    let mut ws = window();
    scene(&mut ws, "sheet-page-refused").expect("a scene");
    assert_eq!(state(&ws)["notice"], "azworkspace-pages-address-invalid");
    assert_eq!(state(&ws)["pages"], 6);
    let mut ws = window();
    scene(&mut ws, "sheet-page-link-refused").expect("a scene");
    assert_eq!(state(&ws)["notice"], "azworkspace-pages-link-not-https");
    assert!(ws.pages_ui.drafts.link.is_empty(), "the link that was typed is gone");
}

#[test]
fn the_proxy_form_scene_has_the_address_and_two_machines_in_it() {
    let mut ws = window();
    scene(&mut ws, "sheet-page-add-proxy").expect("a scene");
    assert_eq!(ws.pages_ui.mode, PageMode::Proxy);
    assert_eq!(ws.pages_ui.vms.len(), 2);
    assert_eq!(ws.pages_ui.drafts.address, "shop.example.org");
}

#[test]
fn the_empty_scene_has_no_page_and_the_limited_scene_is_a_member_who_acts() {
    let mut ws = window();
    scene(&mut ws, "pages-empty").expect("a scene");
    assert_eq!(state(&ws)["pages"], 0);
    let mut ws = window();
    scene(&mut ws, "pages-limited").expect("a scene");
    assert!(state(&ws)["actor"].as_str().is_some_and(|actor| actor.starts_with("clara@")));
    assert!(!ws.may_change_pages());
}

#[test]
fn the_link_scene_text_is_made_up_and_never_a_real_link() {
    assert!(MADE_UP_LINK.starts_with("https://view.example.org/"));
    assert!(MADE_UP_LINK.ends_with(&"1".repeat(64)));
}

#[test]
fn the_connect_scenes_walk_the_shop_through_the_sheets() {
    for (name, sheet) in [
        ("page-connect-card", "page"),
        ("sheet-page-connect-domain", "page-connect"),
        ("sheet-page-connect-token", "page-connect"),
        ("sheet-page-connect-target", "page-connect"),
        ("sheet-page-connect-progress", "page-connect-progress"),
        ("sheet-page-connect-red", "page-connect-progress"),
        ("sheet-page-connect-again", "page-connect-progress"),
        ("sheet-page-connect-provider-key", "page-connect"),
        ("sheet-page-connect-served", "page-connect-progress"),
        ("sheet-page-connect-no-owner-key", "page-connect-progress"),
        ("sheet-page-connect-ask-token", "page-connect-progress"),
    ] {
        let mut ws = window();
        scene(&mut ws, name).expect("a scene");
        assert_eq!(state(&ws)["sheet"], sheet, "{name}");
    }
    let mut ws = window();
    scene(&mut ws, "sheet-page-connect-domain").expect("a scene");
    assert_eq!(ws.connect_ui.found.as_ref().and_then(|f| f.provider.as_deref()), Some("Cloudflare"));
    let done = |ws: &Ws| ws.connect_ui.rows.iter().filter(|row| **row == crate::ws_connect::Row::Done).count();
    scene(&mut ws, "sheet-page-connect-progress").expect("a scene");
    assert_eq!(done(&ws), 5);
    scene(&mut ws, "sheet-page-connect-red").expect("a scene");
    assert_eq!(done(&ws), 3);
    assert!(matches!(ws.connect_ui.rows[3], crate::ws_connect::Row::Failed(_)));
    scene(&mut ws, "sheet-page-connect-again").expect("a scene");
    assert_eq!(done(&ws), 5);
    scene(&mut ws, "sheet-page-connect-provider-key").expect("a scene");
    assert_eq!(ws.connect_ui.way(), Some(azworkspace_core::connect::Way::Provider(azworkspace_core::providers::ProviderId::Hetzner)));
    assert!(matches!(ws.connect_ui.access, crate::ws_connect::Access::Missing));
    scene(&mut ws, "sheet-page-connect-served").expect("a scene");
    assert_eq!(done(&ws), 5);
    assert_eq!(ws.connect_ui.registration, Some(azworkspace_core::connect::Registration::AlreadyServed));
    scene(&mut ws, "sheet-page-connect-no-owner-key").expect("a scene");
    assert_eq!(done(&ws), 3);
    assert!(matches!(&ws.connect_ui.rows[3], crate::ws_connect::Row::Failed(stop) if stop.fix == azworkspace_core::connect::ConnectFix::ImportKey));
}
