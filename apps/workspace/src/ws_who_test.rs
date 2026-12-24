use std::path::PathBuf;

use azul_appkit::azlin_config::AzlinConfig;
use azworkspace_core::{admin_model::Workspace, limits::Limits};

use super::*;
use crate::{has_id, ws::Services, ws_actions::Effect, Manager};

fn new_account() -> Manager {
    let mut m = Manager::for_test(PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json"), AzlinConfig::parse("{}").0.updates);
    m.ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), Workspace::default(), Limits::default(), Services::sample(), None);
    m.ws.workspace.who = Who::NotSaid;
    m
}

fn overview(m: &Manager) -> Dom {
    crate::ws_overview::page(m, &RefAny::new(0u8), &m.ws.lines())
}

#[test]
fn a_new_account_sees_the_question_and_nothing_else() {
    let _words = crate::l10n::in_english();
    let m = new_account();
    let dom = overview(&m);
    for who in Who::ANSWERS {
        assert!(has_id(&dom, &format!("workspace-who-{}", who.name())), "{}", who.name());
    }
    assert!(has_id(&dom, "workspace-start-join"), "whoever was invited has the way in");
    assert!(!has_id(&dom, "workspace-guide") && !has_id(&dom, "workspace-tiles"));
}

#[test]
fn an_answer_ends_the_question_is_saved_and_leads_to_what_fits() {
    let _words = crate::l10n::in_english();
    let mut m = new_account();
    let effects = ws_actions::reduce(&mut m.ws, Act::IAm(Who::Business));
    assert!(effects.iter().any(|effect| matches!(effect, Effect::Save)));
    assert_eq!(m.ws.workspace.who, Who::Business);
    let dom = overview(&m);
    assert!(!has_id(&dom, "workspace-who"), "there is no second question");
    assert!(has_id(&dom, "workspace-guide-website") && has_id(&dom, "workspace-guide-email"));
    assert!(!has_id(&dom, "workspace-guide-server"), "the website asks for a server when it needs one");
    assert!(!has_id(&dom, "workspace-tiles"), "nothing is there to count");
}

#[test]
fn the_settings_have_the_same_choice() {
    let _words = crate::l10n::in_english();
    let mut m = new_account();
    m.ws.open_section(crate::ws_nav::Section::Settings);
    m.ws.tab = 1;
    assert!(has_id(&crate::ws_settings::page(&m, &RefAny::new(0u8)), "workspace-who-setting"));
}
