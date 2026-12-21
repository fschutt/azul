//! The widgets follow the accessibility settings of the system: a switch shows its on and off marks (`on-off-labels: active`), and a
//! message whose kind is a colour carries a sign of it (`differentiate-without-color: active`). With the settings off neither has a
//! box, so a window without them is laid out as before.

use std::sync::Arc;

use azul_core::{
    dom::{Dom, DomId, NodeId},
    geom::{LogicalRect, LogicalSize},
    resources::RendererResources,
};
use azul_css::{
    accessibility::{AccessibilityPreferences, SettingState},
    system::{defaults, SystemStyle},
    AzString,
};
use azul_layout::{
    callbacks::ExternalSystemCallbacks,
    widgets::{
        alert::{Alert, AlertKind},
        info_bar::InfoBar,
        switch::Switch,
        themes::UiTheme,
        toast::{Toast, ToastKind},
    },
    window::LayoutWindow,
    window_state::FullWindowState,
};
use rust_fontconfig::FcFontCache;

const THEMES: [UiTheme; 2] = [UiTheme::Flat, UiTheme::Flora];

fn window_with(preferences: AccessibilityPreferences, content: Dom) -> LayoutWindow {
    let mut lw = LayoutWindow::new(FcFontCache::default()).expect("a layout window");
    lw.set_system_style(Arc::new(SystemStyle {
        preferences,
        ..defaults::macos_modern_light()
    }));
    let mut ws = FullWindowState::default();
    ws.size.dimensions = LogicalSize::new(400.0, 300.0);
    lw.current_window_state = ws.clone();
    let dom = Dom::create_body().with_css("margin: 0;").with_child(content);
    let styled = lw.style_user_dom_for(dom, &ws);
    lw.layout_and_generate_display_list(
        styled,
        &ws,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut None,
    )
    .expect("the page lays out");
    lw
}

fn node_of(lw: &LayoutWindow, class: &str) -> NodeId {
    let nodes = &lw.layout_results[&DomId::ROOT_ID].styled_dom.node_data;
    (0..nodes.as_ref().len())
        .map(NodeId::new)
        .find(|n| nodes.as_container()[*n].has_class(class))
        .unwrap_or_else(|| panic!("no .{class}"))
}

/// The box of the first node of `class`, `None` when it has none (`display: none`).
fn box_of(lw: &LayoutWindow, class: &str) -> Option<LogicalRect> {
    let node = node_of(lw, class);
    lw.layout_results[&DomId::ROOT_ID]
        .layout_tree
        .dom_to_layout
        .get(&node)?
        .first()?;
    lw.get_node_layout_rect(azul_core::dom::DomNodeId {
        dom: DomId::ROOT_ID,
        node: azul_core::styled_dom::NodeHierarchyItemId::from_crate_internal(Some(node)),
    })
}

fn labels_on() -> AccessibilityPreferences {
    AccessibilityPreferences {
        on_off_labels: SettingState::On,
        ..Default::default()
    }
}

fn no_colour() -> AccessibilityPreferences {
    AccessibilityPreferences {
        differentiate_without_color: SettingState::On,
        ..Default::default()
    }
}

#[test]
fn a_switch_shows_its_marks_only_when_the_system_asks() {
    for theme in THEMES {
        for checked in [false, true] {
            let switch = || Switch::create(checked).with_theme(theme).dom();
            let plain = window_with(AccessibilityPreferences::default(), switch());
            assert_eq!(box_of(&plain, "__azul-native-switch-off-mark"), None, "{theme:?}: no mark by default");
            assert_eq!(box_of(&plain, "__azul-native-switch-on-mark"), None);

            let marked = window_with(labels_on(), switch());
            let track = box_of(&marked, "__azul-native-switch").expect("the track");
            assert_eq!(Some(track), box_of(&plain, "__azul-native-switch"), "{theme:?}: the marks do not resize the switch");
            let middle = track.origin.x + track.size.width / 2.0;
            let off = box_of(&marked, "__azul-native-switch-off-mark").expect("the ring");
            let on = box_of(&marked, "__azul-native-switch-on-mark").expect("the bar");
            assert!(off.origin.x >= middle && off.origin.x + off.size.width <= track.origin.x + track.size.width, "{theme:?}: {off:?} in {track:?}");
            assert!(on.origin.x >= track.origin.x && on.origin.x + on.size.width <= middle, "{theme:?}: {on:?} in {track:?}");
            for mark in [off, on] {
                let centre = mark.origin.y + mark.size.height / 2.0;
                assert!((centre - (track.origin.y + track.size.height / 2.0)).abs() < 1.0, "{theme:?}: {mark:?} is centred");
            }
        }
    }
}

/// The knob hides the mark of the other state: it is painted after both.
#[test]
fn the_knob_of_a_switch_covers_the_mark_of_the_other_state() {
    for theme in THEMES {
        let lw = window_with(labels_on(), Switch::create(false).with_theme(theme).dom());
        let list = &lw.layout_results[&DomId::ROOT_ID].display_list;
        let place = |class: &str, last: bool| {
            let node = node_of(&lw, class);
            let mut at = (0..list.items.len()).filter(|i| list.node_mapping.get(*i).copied().flatten() == Some(node));
            if last { at.next_back() } else { at.next() }.unwrap_or_else(|| panic!(".{class} paints nothing"))
        };
        let knob = place("__azul-native-switch-knob", false);
        assert!(place("__azul-native-switch-on-mark", true) < knob, "{theme:?}: the bar lies under the knob");
        assert!(place("__azul-native-switch-off-mark", true) < knob, "{theme:?}: and so does the ring");
    }
}

#[test]
fn a_kind_that_is_a_colour_gets_a_sign_for_a_user_who_does_not_see_it() {
    const SIGN: &str = "__azul-native-kind-sign";
    let text = || AzString::from("Saved");
    let messages: [fn(AzString) -> Dom; 3] = [
        |t| Alert::with_kind(t, AlertKind::Success).dom(),
        |t| Toast::with_kind(t, ToastKind::Danger).dom(),
        |t| InfoBar::create(t).with_kind(AlertKind::Warning).dom(),
    ];
    for message in messages {
        let plain = window_with(AccessibilityPreferences::default(), message(text()));
        assert_eq!(box_of(&plain, SIGN), None, "no sign by default");
        let signed = window_with(no_colour(), message(text()));
        assert!(box_of(&signed, SIGN).is_some(), "the sign has a box");
    }
    // the plain notice is the one without a sign
    let notice = window_with(no_colour(), Alert::create(text()).dom());
    let nodes = &notice.layout_results[&DomId::ROOT_ID].styled_dom.node_data;
    assert!(nodes.as_ref().iter().all(|n| !n.has_class(SIGN)));
}
