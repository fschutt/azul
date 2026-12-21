use super::*;
use crate::ws_nav::View;

#[test]
fn every_scene_shows_its_page_with_an_answer() {
    for name in SCENES {
        let mut ws = Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), azworkspace_core::admin_model::Workspace::default(), azworkspace_core::limits::Limits::default(), crate::ws::Services::sample(), None);
        scene(&mut ws, name).unwrap();
        let advanced = name.starts_with("databases");
        assert_eq!(ws.view() == View::Databases, advanced, "{name}");
        assert_eq!(ws.site_ui.adv.held.is_some(), advanced, "{name}");
        assert_eq!(ws.site_ui.days.len(), usize::from(!advanced), "{name}");
        assert!(crate::ws_e2e::SCENES.contains(&name), "{name}");
    }
}
