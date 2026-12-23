//! The flows that are begun, the frame round their pages, and what a key does in them.

use azul_appkit::azlin_config::UpdatesSection;

use super::*;
use crate::{has_id, model::Step};

fn manager() -> Manager {
    Manager::for_test(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json"), UpdatesSection::default())
}

/// The install on `step`.
fn at(step: Step) -> Manager {
    let mut m = manager();
    m.ws.flows.open(Flow::Apps);
    m.wizard.step = step;
    m
}

fn drawn(m: &Manager) -> Dom {
    on_show(m, &RefAny::new(0u8)).expect("a flow is shown")
}

#[test]
fn a_page_of_the_sidebar_keeps_the_flow_and_the_overview_goes_on_with_it() {
    let _words = crate::l10n::in_english();
    let mut m = at(Step::Components);
    m.ws.open_section(crate::ws_nav::Section::Servers);
    assert_eq!((m.ws.flows.shown(), m.ws.flows.begun()), (None, vec![Flow::Apps]));
    m.ws.open_section(crate::ws_nav::Section::Overview);
    let app = RefAny::new(0u8);
    let overview = crate::ws_overview::page(&m, &app, &m.ws.lines());
    assert!(has_id(&overview, "workspace-flow-card-apps") && !has_id(&overview, "workspace-install-card"));
    ws_actions::reduce(&mut m.ws, Act::Flow(FlowAct::Continue(Flow::Apps)));
    assert_eq!((m.ws.flows.shown(), m.wizard.step), (Some(Flow::Apps), Step::Components), "on the step it was left on");
}

#[test]
fn a_flow_that_ended_is_not_begun_again_by_an_old_card() {
    let mut m = at(Step::Components);
    ws_actions::reduce(&mut m.ws, Act::Flow(FlowAct::Discard(Flow::Apps)));
    ws_actions::reduce(&mut m.ws, Act::Flow(FlowAct::Continue(Flow::Apps)));
    assert_eq!((m.ws.flows.shown(), m.ws.flows.begun()), (None, vec![]));
}

#[test]
fn the_frame_has_the_buttons_that_the_step_has() {
    let _words = crate::l10n::in_english();
    for (step, cancel, back) in [(Step::Welcome, true, false), (Step::Components, true, true), (Step::Installing, false, false), (Step::Finish, false, false)] {
        for phone in [false, true] {
            let mut m = at(step);
            m.ws.phone = phone;
            let dom = drawn(&m);
            assert!(has_id(&dom, "workspace-flow-apps") && has_id(&dom, "workspace-flow-page") && has_id(&dom, "workspace-flow-main"), "{step:?}");
            assert_eq!((has_id(&dom, "workspace-flow-cancel"), has_id(&dom, "workspace-flow-back")), (cancel, back), "{step:?}, phone: {phone}");
        }
    }
}

#[test]
fn enter_is_the_main_button_and_escape_is_cancel_while_nothing_lies_over_the_flow() {
    let mut m = at(Step::Components);
    let button = |m: &Manager, key, back, focus| button_of(&m.ws, key, back, focus);
    assert_eq!(button(&m, VirtualKeyCode::Return, false, false), Some(Button::Main));
    assert_eq!(button(&m, VirtualKeyCode::Return, false, true), None, "what has the focus takes it");
    assert_eq!(button(&m, VirtualKeyCode::Escape, false, true), Some(Button::Cancel));
    assert_eq!(button(&m, VirtualKeyCode::Escape, true, false), Some(Button::Back), "the BACK of a phone");
    assert_eq!(button(&m, VirtualKeyCode::A, false, false), None);
    m.ws.sheet = Sheet::Question(Box::new(Act::Flow(FlowAct::Discard(Flow::Apps))));
    assert_eq!(button(&m, VirtualKeyCode::Escape, false, false), None, "it closes the question first");
    m.ws.sheet = Sheet::None;
    m.ws.flows.hide();
    assert_eq!(button(&m, VirtualKeyCode::Return, false, false), None);
}

#[test]
fn a_main_button_that_waits_says_why_and_does_nothing() {
    let _words = crate::l10n::in_english();
    let mut m = at(Step::Installing);
    m.busy = true;
    let app = RefAny::new(0u8);
    let page = page_of(&m, &app, Flow::Apps);
    assert!(matches!(&page.main, Main::Held { why, .. } if !why.is_empty()));
    assert_eq!(press_of(&m, &app, Button::Main), None);
    m.busy = false;
    m.wizard.progress.finished = true;
    assert_eq!(press_of(&m, &app, Button::Main), Some(Press::Apps(wizard::Press::Next)));
}
