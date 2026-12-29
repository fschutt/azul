//! What the pointer changes on a page is painted into the list that is there, and the list is then the one a build
//! makes. Counted in lists built, and compared item by item.

// a test sets the one preference it is about
#![allow(clippy::field_reassign_with_default)]

use azul_core::{
    dom::{Dom, DomNodeId, IdOrClass},
    events::{EventData, EventSource},
    geom::LogicalSize,
    resources::RendererResources,
    styled_dom::{NodeHierarchyItemId, StyledDom},
    task::{Instant, SystemTick},
};
use azul_css::{
    accessibility::{AccessibilityPreferences, ContrastPreference},
    props::basic::color::ColorU,
    system::SystemStyle,
};
use rust_fontconfig::FcFontCache;

use super::*;
use crate::{
    callbacks::ExternalSystemCallbacks, solver3::display_list::DisplayListItem, window_state::FullWindowState,
};

const CSS: &str = "* { margin: 0; padding: 0; } body { font-size: 14px; width: 800px; height: 600px; background: #ffffff; \
     color: #000000; } \
     .link:hover { color: #0000ff; } \
     .row { color: #111111; border-bottom: 1px solid; } .row:hover { color: #ffffff; background: #0044cc; } \
     .row:active { color: #ffee00; } \
     .own { color: #008800; } \
     .shape:hover { cursor: pointer; } \
     .big { transform: scale(1.1); } .big:hover { transform: scale(1.5); } \
     .fill:hover { background: #000000; }";

fn state() -> FullWindowState {
    let mut state = FullWindowState::default();
    state.size.dimensions = LogicalSize::new(800.0, 600.0);
    state
}

fn boxed(class: &str, children: Vec<Dom>) -> Dom {
    let ids: azul_core::dom::IdOrClassVec = vec![IdOrClass::Class(class.to_string().into())].into();
    let mut dom = Dom::create_div().with_ids_and_classes(ids);
    for child in children {
        dom.add_child(child);
    }
    dom
}

fn text(content: &str) -> Dom {
    Dom::create_text_do_not_use_without_block_level_wrapper(content)
}

/// A page with one box for each class in the CSS, followed by `paragraphs` paragraphs. `preferences` are the
/// accessibility settings of the user.
fn page(paragraphs: usize, preferences: AccessibilityPreferences) -> LayoutWindow {
    let mut dom = Dom::create_body()
        .with_child(boxed("link", vec![text("a link")]))
        .with_child(boxed("row", vec![boxed("name", vec![text("a row")]), boxed("own", vec![text("a mark of its own")])]))
        .with_child(boxed("shape", vec![text("a hand")]))
        .with_child(boxed("big", vec![text("it grows")]))
        .with_child(boxed("fill", vec![text("a button")]));
    for i in 0..paragraphs {
        dom.add_child(boxed("line", vec![text(&format!("paragraph {i}"))]));
    }
    let styled = StyledDom::create(&mut dom, azul_css::parser2::new_from_str(CSS).0);
    let mut lw = LayoutWindow::new(FcFontCache::build()).expect("a window");
    lw.current_window_state = state();
    let mut style = SystemStyle::default();
    style.preferences = preferences;
    lw.set_system_style(std::sync::Arc::new(style));
    lw.set_system_animations(false);
    lw.settings.window.patch_verify = true;
    lw.layout_and_generate_display_list(
        styled,
        &state(),
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut Some(Vec::new()),
    )
    .expect("a layout pass");
    // The scroll bar of a long page needs a second display list: the first one is built before the GPU keys of the bar
    // exist. Build it now, so that the tests only count the lists that a change of state causes.
    lw.regenerate_display_list_for_dom(DomId::ROOT_ID);
    lw.frame_report.reset_counters();
    lw
}

fn node(lw: &LayoutWindow, class: &str) -> NodeId {
    let nodes = lw.layout_results[&DomId::ROOT_ID].styled_dom.node_data.as_container();
    (0..nodes.len())
        .map(NodeId::new)
        .find(|n| nodes[*n].get_ids_and_classes().iter().any(|c| c.as_class() == Some(class)))
        .expect("a node of the class")
}

/// The event `what` at the node of `class`, as a pass hands it on.
fn event(lw: &LayoutWindow, what: EventType, class: &str) -> SyntheticEvent {
    let target = DomNodeId {
        dom: DomId::ROOT_ID,
        node: NodeHierarchyItemId::from_crate_internal(Some(node(lw, class))),
    };
    SyntheticEvent::new(what, EventSource::User, target, Instant::Tick(SystemTick { tick_counter: 0 }), EventData::None)
}

fn shows(lw: &mut LayoutWindow, what: EventType, class: &str) -> ProcessEventResult {
    let event = event(lw, what, class);
    lw.show_pointer_states(&[event])
}

/// The items of the list as they are shown.
fn shown(lw: &LayoutWindow) -> Vec<String> {
    let list = &lw.layout_results[&DomId::ROOT_ID].display_list;
    (0..list.items.len()).map(|i| lw.shown_item(DomId::ROOT_ID, list, i)).collect()
}

/// The colours the text inside `class` is painted in.
fn inks(lw: &LayoutWindow, class: &str) -> Vec<ColorU> {
    let result = &lw.layout_results[&DomId::ROOT_ID];
    let boxes = &result.layout_tree.dom_to_layout[&node(lw, class)];
    (result.display_list.items.iter().zip(&result.display_list.layout_node_mapping))
        .filter_map(|(item, tag)| match (item, tag) {
            (DisplayListItem::Text { color, .. }, Some((index, _))) => {
                boxes.iter().any(|at| at.index() == *index).then_some(*color)
            }
            _ => None,
        })
        .collect()
}

const fn rgb(r: u8, g: u8, b: u8) -> ColorU {
    ColorU { r, g, b, a: 255 }
}

/// The list as it was left is the one a build makes now.
fn assert_as_built(lw: &mut LayoutWindow, when: &str) {
    let left = shown(lw);
    lw.regenerate_display_list_for_dom(DomId::ROOT_ID);
    let built = shown(lw);
    assert_eq!(left.len(), built.len(), "{when}: the items");
    for (i, (left, built)) in left.iter().zip(&built).enumerate() {
        assert_eq!(left, built, "{when}: item {i}");
    }
}

/// A link that takes another colour under the pointer costs its own text, on a long page as on a short one.
#[test]
fn a_link_takes_its_colour_and_no_list_is_built() {
    for paragraphs in [3, 300] {
        let mut lw = page(paragraphs, AccessibilityPreferences::default());
        assert_eq!(inks(&lw, "link"), [rgb(0, 0, 0)]);
        for _ in 0..2 {
            for (what, ink) in [(EventType::MouseEnter, rgb(0, 0, 255)), (EventType::MouseLeave, rgb(0, 0, 0))] {
                let built = lw.frame_report.dl_rebuilds;
                assert_eq!(shows(&mut lw, what, "link"), ProcessEventResult::ShouldReRenderCurrentWindow);
                assert_eq!(lw.frame_report.dl_rebuilds, built, "{paragraphs} paragraphs, {what:?}: a list was built");
                assert_eq!(inks(&lw, "link"), [ink], "{paragraphs} paragraphs, {what:?}");
            }
        }
        assert_as_built(&mut lw, "the pointer left the link");
    }
}

/// A row with a background and a text colour of the state: what is inside it inherits the colour, a mark with a colour
/// of its own keeps it, and the border without one is drawn in the text's.
#[test]
fn a_row_takes_its_background_its_colour_and_its_border() {
    let mut lw = page(30, AccessibilityPreferences::default());
    let (name, own) = (inks(&lw, "name"), inks(&lw, "own"));
    assert_eq!((name[0], own[0]), (rgb(17, 17, 17), rgb(0, 136, 0)), "premise");
    let _ = shows(&mut lw, EventType::MouseEnter, "row");
    assert_eq!((lw.frame_report.dl_rebuilds, inks(&lw, "name")[0]), (0, rgb(255, 255, 255)));
    assert_eq!(inks(&lw, "own"), own, "its own colour stays");
    assert_as_built(&mut lw, "the pointer is on the row");
    let _ = shows(&mut lw, EventType::MouseDown, "row");
    assert_eq!(inks(&lw, "name")[0], rgb(255, 238, 0), "pressed");
    assert_as_built(&mut lw, "the row is pressed");
    let _ = shows(&mut lw, EventType::MouseUp, "row");
    assert_eq!(inks(&lw, "name")[0], rgb(255, 255, 255), "let go, and the pointer is still on it");
    let _ = shows(&mut lw, EventType::MouseLeave, "row");
    assert_eq!(inks(&lw, "name"), name);
    assert_as_built(&mut lw, "the pointer left the row");
}

/// What a key pressed is let go when the key goes up, and a key that pressed nothing lets go of nothing.
#[test]
fn a_key_lets_go_of_what_it_pressed() {
    let mut lw = page(3, AccessibilityPreferences::default());
    let row = node(&lw, "row");
    let pressed = BTreeMap::from([(DomId::ROOT_ID, vec![row])]);
    let ink = |lw: &LayoutWindow| inks(lw, "name")[0];
    let _ = lw.restyle_pressed(&pressed, PressedBefore::Stay);
    let _ = shows(&mut lw, EventType::KeyUp, "row");
    assert_eq!(ink(&lw), rgb(255, 238, 0), "the pointer pressed it, not a key");
    lw.focus_manager.pressed_by_key = true;
    let _ = shows(&mut lw, EventType::KeyUp, "row");
    assert_eq!((ink(&lw), lw.focus_manager.pressed_by_key), (rgb(17, 17, 17), false));
}

/// The shape of the pointer paints nothing, a `transform` is a value of the list: neither builds one.
#[test]
fn a_cursor_and_a_transform_build_no_list() {
    let mut lw = page(3, AccessibilityPreferences::default());
    let before = shown(&lw);
    let _ = shows(&mut lw, EventType::MouseEnter, "shape");
    assert_eq!((shown(&lw), lw.frame_report.dl_rebuilds), (before, 0), "the pointer is a hand");
    let _ = shows(&mut lw, EventType::MouseEnter, "big");
    assert_eq!(lw.frame_report.dl_rebuilds, 0, "it grows");
    assert!(lw.pending_css_dirty.is_none(), "and nothing is owed");
}

/// Under increased contrast the letters on a background take the colour they can be read in on it: a background that
/// turns black under black letters turns the letters too.
#[test]
fn letters_can_be_read_on_the_background_of_a_state() {
    let mut preferences = AccessibilityPreferences::default();
    preferences.contrast = ContrastPreference::More;
    let mut lw = page(3, preferences);
    let dark = |ink: ColorU| u32::from(ink.r) + u32::from(ink.g) + u32::from(ink.b) < 384;
    assert!(dark(inks(&lw, "fill")[0]), "premise: dark letters on a light page");
    let _ = shows(&mut lw, EventType::MouseEnter, "fill");
    assert!(!dark(inks(&lw, "fill")[0]), "light letters on black: {:?}", inks(&lw, "fill"));
    assert_as_built(&mut lw, "the pointer is on the button");
}
