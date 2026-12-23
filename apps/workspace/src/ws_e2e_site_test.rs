use super::*;
use crate::ws_nav::View;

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
