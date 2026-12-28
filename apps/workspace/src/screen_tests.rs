//! Where a start opens: always the frame of the workspace, never the install by itself; the names of the old
//! screens open the section that took their place; and the app starts in Flora with no settings file.

use super::*;
use crate::{
    ws_actions::Act,
    ws_flow::{Flow, FlowAct},
    ws_nav::Section,
};

fn manager() -> Manager {
    Manager::for_test(PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json"), UpdatesSection::default())
}

/// A window with an address to download the apps from. The install of the apps is only offered with such an address (`install_way`).
fn manager_that_fetches() -> Manager {
    let mut m = manager();
    m.updates = azul_appkit::azlin_config::AzlinConfig::parse(r#"{"updates": {"allow_unsigned": true, "manifest_url": "https://example.org/updates.json"}}"#).0.updates;
    m
}

/// The case of a start: what is installed, whether an app asked for its update, whether the window is a phone's.
struct Case {
    name: &'static str,
    apps: bool,
    applying: bool,
    phone: bool,
    section: Section,
    card: bool,
}

const CASES: [Case; 5] = [
    Case { name: "fresh", apps: false, applying: false, phone: false, section: Section::Overview, card: true },
    Case { name: "apps installed", apps: true, applying: false, phone: false, section: Section::Overview, card: false },
    Case { name: "an app's update request", apps: true, applying: true, phone: false, section: Section::Updates, card: false },
    Case { name: "phone", apps: false, applying: false, phone: true, section: Section::Overview, card: false },
    Case { name: "phone with an update request", apps: false, applying: true, phone: true, section: Section::Updates, card: false },
];

#[test]
fn every_start_opens_the_frame_and_never_the_install_by_itself() {
    let _words = crate::l10n::in_english();
    let app = RefAny::new(0u8);
    for case in &CASES {
        let mut m = manager_that_fetches();
        // a new user is first asked what the workspace is for: answer it with "office", so that the pages are shown
        m.ws.workspace.wants = azworkspace_core::wants::Wants::of(&[azworkspace_core::wants::Want::Office]);
        if case.apps {
            m.apps = model::sample_installed(1_800_000_000);
        }
        m.ws.set_phone(case.phone);
        begin(&mut m, None, case.applying);
        assert_eq!(shows(&m), Shows::Frame, "{}: the frame", case.name);
        assert_eq!(m.ws.flows.shown(), None, "{}: the install waits for the card's button", case.name);
        assert_eq!(m.ws.section, case.section, "{}", case.name);
        if case.section == Section::Overview {
            let page = crate::ws_overview::page(&m, &app, &m.ws.lines());
            assert_eq!(has_id(&page, "workspace-install-card"), case.card, "{}: the card of no apps", case.name);
        }
        assert_ne!(place_name(&m), "wizard", "{}", case.name);
    }
}

#[test]
fn the_names_of_the_old_screens_open_the_sections_that_took_their_place() {
    for applying in [false, true] {
        assert_eq!(start_place(Some("apps"), applying), (Section::Updates, 1));
        assert_eq!(start_place(Some("updates"), applying), (Section::Updates, 1));
        assert_eq!(start_place(Some("settings"), applying), (Section::Settings, 0));
        assert_eq!(start_place(Some("channel"), applying), (Section::Settings, 3));
        let (section, tab) = start_place(Some("requests"), applying);
        assert_eq!((section, section.view_at(tab)), (Section::Pages, crate::ws_nav::View::Requests));
    }
    assert_eq!(start_place(Some("wizard"), false), (Section::Overview, 0), "the install is never opened at the start");
    assert_eq!(start_place(Some("auto"), false), (Section::Overview, 0));
    assert_eq!(start_place(Some("workspace"), false), (Section::Overview, 0));
    assert_eq!(start_place(None, false), (Section::Overview, 0));
    assert_eq!(start_place(None, true), (Section::Updates, 1), "an app that asked for its update");
    for name in SCREENS {
        let (section, _) = start_place(Some(name), false);
        assert!(matches!(section, Section::Overview | Section::Updates | Section::Settings), "{name}");
    }
}

/// The name of the area opens its own page; what is about the apps opens them.
#[test]
fn updates_opens_its_own_page_and_an_apps_line_opens_the_apps() {
    let _words = crate::l10n::in_english();
    let mut m = manager();
    m.ws.open_section(Section::Updates);
    assert_eq!((m.ws.view(), place_name(&m)), (ws_nav::View::Updates, "workspace"));
    begin(&mut m, Some("apps"), false);
    assert_eq!((m.ws.view(), place_name(&m)), (ws_nav::View::Apps, "apps"));
    begin(&mut m, Some("channel"), false);
    assert_eq!((m.ws.view(), place_name(&m)), (ws_nav::View::Channel, "channel"));
    begin(&mut m, Some("settings"), false);
    assert_eq!((m.ws.view(), place_name(&m)), (ws_nav::View::General, "settings"));
}

#[test]
fn the_card_opens_the_install_on_a_computer_and_finish_lands_in_updates() {
    let _words = crate::l10n::in_english();
    let mut m = manager_that_fetches();
    wizard::open(&mut m);
    assert_eq!(m.ws.flows.shown(), Some(Flow::Apps));
    assert_eq!(place_name(&m), "wizard");
    let app = RefAny::new(0u8);
    let discard = Act::Flow(FlowAct::Discard(Flow::Apps));
    let cancel = |m: &Manager| ws_flow::press_of(m, &app, ws_flow::Button::Cancel);
    assert_eq!(cancel(&m), Some(ws_flow::Press::Act(Box::new(discard.clone()))), "nothing was picked on the first step");
    m.wizard.step = model::Step::Components;
    assert_eq!(cancel(&m), Some(ws_flow::Press::Act(Box::new(Act::Ask(Box::new(discard.clone()))))), "what was picked is asked about");
    m.wizard.step = model::Step::Installing;
    assert_eq!(cancel(&m), None, "an install that runs is not cut");
    ws_actions::reduce(&mut m.ws, discard);
    assert!(m.ws.flows.shown().is_none() && !m.ws.flows.is_begun(Flow::Apps));
    let mut phone = manager_that_fetches();
    phone.ws.set_phone(true);
    wizard::open(&mut phone);
    assert_eq!(phone.ws.flows.shown(), None, "a phone installs no apps");
}

#[test]
fn the_app_starts_in_flora_with_no_settings_file() {
    let kit = azul_appkit::ui::create_kit_in(SPEC, ABOUT, &SHORTCUTS, &[], AppArgs::default(), &azul_appkit::ui::KitWorld::sandbox());
    let mut kit = kit;
    let theme = kit.downcast_ref::<azul_appkit::ui::Kit>().map(|k| k.effective().0);
    assert_eq!(theme, Some(azul_appkit::args::Theme::Flora));
}
