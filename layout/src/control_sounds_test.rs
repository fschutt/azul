//! A press and a menu of a laid-out window ask for their sounds.

use alloc::{vec, vec::Vec};

use azul_core::{
    a11y::{AccessibilityInfo, AccessibilityRole, AccessibilityState},
    callbacks::Update,
    dom::{Dom, EventFilter, HoverEventFilter, NodeId, NodeType, TabIndex},
    events::EventData,
    geom::{LogicalPosition, LogicalRect, LogicalSize},
    menu::{Menu, MenuItem, StringMenuItem},
    refany::RefAny,
    resources::RendererResources,
    sound::SoundPlatform,
    styled_dom::StyledDom,
    task::{Instant, SystemTick},
};
use azul_css::system::AudioMetrics;
use rust_fontconfig::FcFontCache;

use super::*;
use crate::{
    callbacks::{CallbackInfo, ExternalSystemCallbacks},
    transient::WindowPresentation,
    window_state::FullWindowState,
};

const WINDOW: LogicalSize = LogicalSize { width: 412.0, height: 915.0 };

/// A window with one surface, which shows its menus inside itself.
fn window() -> (LayoutWindow, FullWindowState) {
    let mut lw = LayoutWindow::new(FcFontCache::default()).expect("a layout window");
    lw.transient_windows.set_shell_presentation(WindowPresentation::OneSurface);
    let mut state = FullWindowState::default();
    state.size.dimensions = WINDOW;
    lw.current_window_state = state.clone();
    (lw, state)
}

/// Lay `page` out with the menus that are open, until it asks for no other pass.
fn show(lw: &mut LayoutWindow, state: &FullWindowState, page: &Dom) {
    for _ in 0..4 {
        let mut dom = page.clone();
        let _ = lw.present_root_overlays(&mut dom, state);
        let styled = StyledDom::create(&mut dom, azul_css::css::Css::empty());
        lw.layout_and_generate_display_list(
            styled,
            state,
            &RendererResources::default(),
            &ExternalSystemCallbacks::rust_internal(),
            &mut Some(Vec::new()),
        )
        .expect("a layout");
        lw.reconcile_transients(state, &mut || Vec::new());
        if !lw.transient_overlays_changed() && !lw.transient_docks_changed() {
            return;
        }
    }
    panic!("the layout never settled");
}

/// What was asked for since the last call.
fn asked(lw: &mut LayoutWindow) -> Vec<(SoundAskedBy, SystemSound)> {
    let before = lw.sound_manager.record_count();
    let _ = lw.sound_manager.process(SoundPlatform::Android, AudioMetrics::default(), None);
    lw.sound_manager.records().skip(before).map(|record| (record.asked_by, record.sound)).collect()
}

fn click(node: usize, source: EventSource) -> SyntheticEvent {
    let target = DomNodeId { dom: DomId::ROOT_ID, node: Some(NodeId::new(node)).into() };
    let now = Instant::Tick(SystemTick { tick_counter: 0 });
    SyntheticEvent::new(EventType::Click, source, target, now, EventData::None)
}

extern "C" fn nothing(_data: RefAny, _info: CallbackInfo) -> Update {
    Update::DoNothing
}

/// A page of five nodes, each with a word the finger lands on: a button, a switch that is off, a button that cannot be
/// used, a `div` an app made into a button, and a plain `div`.
fn page() -> Dom {
    let with_a_word =
        |control: Dom| control.with_child(Dom::create_text_do_not_use_without_block_level_wrapper("word"));
    let with_the_role = |role, states: &[AccessibilityState]| {
        let info = AccessibilityInfo { role, states: states.to_vec().into(), ..AccessibilityInfo::default() };
        with_a_word(Dom::create_div().with_accessibility_info(info))
    };
    Dom::create_body().with_children(
        vec![
            with_the_role(AccessibilityRole::PushButton, &[]),
            with_the_role(AccessibilityRole::Switch, &[AccessibilityState::CheckedFalse]),
            with_the_role(AccessibilityRole::PushButton, &[AccessibilityState::Unavailable]),
            with_a_word(
                Dom::create_div()
                    .with_callback(EventFilter::Hover(HoverEventFilter::Click), RefAny::new(0_u32), nothing as usize)
                    .with_tab_index(TabIndex::Auto),
            ),
            with_a_word(Dom::create_div()),
        ]
        .into(),
    )
}

/// The nodes of the five words.
fn words(lw: &LayoutWindow) -> Vec<usize> {
    let nodes = lw.layout_results[&DomId::ROOT_ID].styled_dom.node_data.as_ref().iter().enumerate();
    nodes.filter(|(_, node)| matches!(node.get_node_type(), NodeType::Text(_))).map(|(at, _)| at).collect()
}

/// The press lands on the word in the control; the control it lies in is the one that sounds.
#[test]
fn a_press_on_the_word_of_a_control_is_the_sound_of_the_control() {
    let (mut lw, state) = window();
    show(&mut lw, &state, &page());
    assert!(asked(&mut lw).is_empty(), "a page that appears is silent");
    let wanted = [Some(SystemSound::Click), Some(SystemSound::ToggleOn), None, Some(SystemSound::Click), None];
    let words = words(&lw);
    assert_eq!(words.len(), wanted.len());
    for (word, wanted) in words.into_iter().zip(wanted) {
        lw.sound_the_press(&[click(word, EventSource::User)]);
        let wanted: Vec<_> = wanted.map(|sound| (SoundAskedBy::Control, sound)).into_iter().collect();
        assert_eq!(asked(&mut lw), wanted, "node {word}");
    }
}

/// Only a press of the user is heard: a click the app made up is none, and neither is a press that is no click (a drag
/// that ends on the button).
#[test]
fn what_the_app_clicks_is_silent() {
    let (mut lw, state) = window();
    show(&mut lw, &state, &page());
    let word = words(&lw)[0];
    let mut up = click(word, EventSource::User);
    up.event_type = EventType::MouseUp;
    lw.sound_the_press(&[click(word, EventSource::Programmatic), up]);
    assert!(asked(&mut lw).is_empty());
}

/// A menu is heard once when it opens and once when it closes, however often the page is laid out in between.
#[test]
fn a_menu_is_heard_when_it_opens_and_when_it_closes() {
    let (mut lw, state) = window();
    let page = page();
    show(&mut lw, &state, &page);
    let menu = Menu::create(vec![MenuItem::String(StringMenuItem::create("Copy".into()))].into());
    let control = LogicalRect::new(LogicalPosition::new(20.0, 100.0), LogicalSize::new(160.0, 40.0));
    assert!(lw.open_menu_overlay(&menu, control, WINDOW));
    show(&mut lw, &state, &page);
    assert_eq!(asked(&mut lw), [(SoundAskedBy::Control, SystemSound::MenuOpen)]);
    show(&mut lw, &state, &page);
    assert!(asked(&mut lw).is_empty(), "it is open still");

    assert!(lw.dismiss_top_overlay_on_escape());
    show(&mut lw, &state, &page);
    assert_eq!(asked(&mut lw), [(SoundAskedBy::Control, SystemSound::MenuClose)]);
}
