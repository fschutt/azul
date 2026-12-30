use azul::prelude::RefAny;

use super::*;
use crate::{has_id, ws_nav::View};

#[test]
fn every_scene_shows_its_page_with_an_answer() {
    for &name in SCENES {
        let mut ws = Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), azworkspace_core::admin_model::Workspace::default(), azworkspace_core::limits::Limits::default(), crate::ws::Services::sample(), None);
        scene(&mut ws, name).unwrap();
        let advanced = name.starts_with("databases");
        assert_eq!(ws.view() == View::Databases, advanced, "{name}");
        assert_eq!(ws.site_ui.adv.held.is_some(), advanced, "{name}");
        // Without a database the page is the guide, and Advanced is not on it.
        assert_eq!(ws.workspace.databases.list.is_empty(), !advanced, "{name}");
        assert!(ws.busy.is_none(), "{name}");
        let of_day = ["site-monitor", "site-versions", "site-health"].iter().any(|start| name.starts_with(start));
        let of_numbers = name.starts_with("site-visitors") || name.starts_with("site-load");
        assert_eq!(ws.site_ui.days.len(), usize::from(of_day), "{name}");
        let host = ws.site_ui.shown(&ws.workspace).unwrap().host;
        assert_eq!(ws.site_ui.numbers.shown(&host).is_some(), of_numbers, "{name}");
        assert_eq!(ws.monitor.export.is_some(), name.ends_with("-file"), "{name}");
        let site = ws.site_ui.shown(&ws.workspace).unwrap();
        assert_eq!(ws.site_ui.changes.shown(&ws.site_ui.changes.scope(&site.networks, &site.host)).is_some(), name.starts_with("site-changes"), "{name}");
        assert!(crate::ws_e2e::SCENES.contains(&name), "{name}");
    }
}

#[test]
fn a_website_leads_to_its_tabs_and_back() {
    let mut ws = Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), azworkspace_core::admin_model::Workspace::default(), azworkspace_core::limits::Limits::default(), crate::ws::Services::sample(), None);
    scene(&mut ws, "site-monitor").unwrap();
    let sites = crate::ws_site::sites(&ws.workspace);
    // only a page that servers serve has something to show there
    let _words = crate::l10n::in_english();
    for page in &ws.workspace.pages.list {
        let card = crate::ws_host_pages::page_card(&ws, &RefAny::new(()), &page.id);
        assert_eq!(has_id(&card, "workspace-page-tab-visitors"), sites.iter().any(|site| site.page == page.id), "{}", page.name);
    }
    for site in &sites {
        for view in Section::Pages.views().iter().copied().filter(|view| view.is_of_a_website()) {
            act(&mut ws, SiteAct::Open { page: site.page.clone(), view });
            assert_eq!((ws.view(), ws.site_ui.shown(&ws.workspace)), (view, Some(site.clone())));
        }
        act(&mut ws, SiteAct::Open { page: site.page.clone(), view: View::Pages });
        assert_eq!((ws.view(), crate::ws_host_pages::open_page(&ws)), (View::Pages, Some(site.page.clone())));
    }
    // a website that was taken off the servers meanwhile: the list, and no other website in its place
    act(&mut ws, SiteAct::Open { page: "pag-gone".to_string(), view: View::SiteHealth });
    assert_eq!(ws.view(), View::Pages);
}

#[test]
fn a_phone_goes_back_from_a_tab_to_the_websites() {
    let mut ws = Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), azworkspace_core::admin_model::Workspace::default(), azworkspace_core::limits::Limits::default(), crate::ws::Services::sample(), None);
    scene(&mut ws, "site-health").unwrap();
    assert!(ws.step_back());
    assert_eq!(ws.view(), View::Pages);
}
