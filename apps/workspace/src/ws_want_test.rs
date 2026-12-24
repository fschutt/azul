use std::path::PathBuf;

use azul_appkit::azlin_config::AzlinConfig;
use azworkspace_core::{admin_model::Workspace, limits::Limits, wants::Wants};

use super::*;
use crate::{
    has_id,
    ws::Services,
    ws_actions::{reduce, Effect},
    Manager,
};

fn new_account() -> Manager {
    let mut m = Manager::for_test(PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json"), AzlinConfig::parse("{}").0.updates);
    m.ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), Workspace::default(), Limits::default(), Services::sample(), None);
    m.ws.workspace.wants = Wants::default();
    m
}

fn overview(m: &Manager) -> Dom {
    crate::ws_overview::page(m, &RefAny::new(0u8), &m.ws.lines())
}

fn saves(effects: &[Effect]) -> bool {
    effects.iter().any(|effect| matches!(effect, Effect::Save))
}

#[test]
fn a_new_account_sees_the_question_and_nothing_else() {
    let _words = crate::l10n::in_english();
    let dom = overview(&new_account());
    for want in Want::ALL {
        assert!(has_id(&dom, &format!("workspace-want-{}", want.name())), "{}", want.name());
    }
    assert!(has_id(&dom, "workspace-want-go") && has_id(&dom, "workspace-start-join"), "whoever was invited has the way in");
    assert!(!has_id(&dom, "workspace-guide") && !has_id(&dom, "workspace-tiles"));
}

#[test]
fn several_answers_are_ticked_and_next_ends_the_question() {
    let _words = crate::l10n::in_english();
    let mut m = new_account();
    // nothing is ticked: Next does nothing, whoever presses it
    assert!(!saves(&reduce(&mut m.ws, Act::Wanted)) && m.ws.workspace.wants.is_open());
    for want in [Want::Software, Want::Website, Want::Office, Want::Software] {
        assert!(!saves(&reduce(&mut m.ws, Act::Want(want))), "a tick is no answer yet");
    }
    assert!(m.ws.workspace.wants.is_open() && has_id(&overview(&m), "workspace-page-want"));
    assert!(saves(&reduce(&mut m.ws, Act::Wanted)));
    assert_eq!(m.ws.workspace.wants, Wants::of(&[Want::Office, Want::Website]));
    let dom = overview(&m);
    assert!(!has_id(&dom, "workspace-page-want"), "there is no second question");
    assert!(has_id(&dom, "workspace-plain-website-go") && has_id(&dom, "workspace-plain-mail-go"));
    assert!(!has_id(&dom, "workspace-guide-server"), "the website asks for a server when it needs one");
    assert!(!has_id(&dom, "workspace-tiles"), "nothing is there to count");
}

#[test]
fn show_everything_ends_the_question_with_one_press() {
    let _words = crate::l10n::in_english();
    let mut m = new_account();
    assert!(!saves(&reduce(&mut m.ws, Act::Want(Want::Office))));
    assert!(saves(&reduce(&mut m.ws, Act::Want(Want::Everything))));
    assert_eq!(m.ws.workspace.wants, Wants::of(&[Want::Office, Want::Everything]), "what was ticked stays ticked");
    assert!(m.ws.wanting.is_open());
}

/// Somebody who has servers and never answered sees them, and what is broken, below the question.
#[test]
fn the_question_hides_nothing_of_a_workspace_with_something_in_it() {
    let _words = crate::l10n::in_english();
    let mut m = new_account();
    m.ws.workspace = Workspace { wants: Wants::default(), ..azworkspace_core::admin_model::sample() };
    let dom = overview(&m);
    assert!(has_id(&dom, "workspace-want-go") && has_id(&dom, "workspace-page-overview") && has_id(&dom, "workspace-tiles"));
    assert!(!has_id(&dom, "workspace-start-join"), "a workspace with something in it is not given up for another one");
}

#[test]
fn the_settings_have_the_same_answers_and_the_last_one_stays() {
    let _words = crate::l10n::in_english();
    let mut m = new_account();
    m.ws.workspace.wants = Wants::of(&[Want::Office]);
    m.ws.open_view(crate::ws_nav::Section::Settings, crate::ws_nav::View::Account);
    assert!(has_id(&crate::ws_settings::page(&m, &RefAny::new(0u8)), "workspace-want-software"));
    assert!(saves(&reduce(&mut m.ws, Act::Want(Want::Software))));
    assert!(saves(&reduce(&mut m.ws, Act::Want(Want::Office))));
    assert_eq!(m.ws.workspace.wants, Wants::of(&[Want::Software]));
    assert!(!saves(&reduce(&mut m.ws, Act::Want(Want::Software))));
    assert_eq!(m.ws.workspace.wants, Wants::of(&[Want::Software]), "the question does not come back by a press");
}
