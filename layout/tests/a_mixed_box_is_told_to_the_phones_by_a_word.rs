//! A box with some of what it covers ticked (the header box of a table) is told to the phones as a box that is neither ticked nor
//! unticked.
//!
//! The element list of the iOS and Android shells had two checked states, so a mixed box was told as unticked. It has three now, and a
//! word for the state the platforms have no flag for, said in the window's language: the app's message of the id, else the engine's.
#![cfg(feature = "a11y")]

use azul_core::{
    dom::{AccessibilityInfo, AccessibilityRole, AccessibilityState, Dom},
    geom::LogicalSize,
    resources::RendererResources,
    styled_dom::StyledDom,
};
use azul_css::AzString;
use azul_layout::{
    callbacks::ExternalSystemCallbacks,
    managers::a11y_snapshot::{A11yChecked, A11yElement, A11ySnapshot, MIXED_WORD_KEY},
    window::LayoutWindow,
    window_state::FullWindowState,
};
use rust_fontconfig::FcFontCache;

/// A box of the table's kind: named, with one state.
fn a_box(name: &'static str, state: Option<AccessibilityState>) -> Dom {
    Dom::create_div().with_accessibility_info(AccessibilityInfo {
        states: state.into_iter().collect::<Vec<_>>().into(),
        ..AccessibilityInfo::named(AzString::from_const_str(name), AccessibilityRole::CheckButton)
    })
}

fn snapshot_of(lw: &mut LayoutWindow, mut dom: Dom) -> A11ySnapshot {
    let styled_dom = StyledDom::create(&mut dom, azul_css::css::Css::empty());
    let mut ws = FullWindowState::default();
    ws.size.dimensions = LogicalSize::new(400.0, 300.0);
    lw.current_window_state = ws.clone();
    let mut dbg = Some(Vec::new());
    lw.layout_and_generate_display_list(
        styled_dom,
        &ws,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut dbg,
    )
    .unwrap();
    lw.build_a11y_snapshot()
}

fn named<'a>(snapshot: &'a A11ySnapshot, label: &str) -> &'a A11yElement {
    snapshot
        .elements
        .iter()
        .find(|e| e.label == label)
        .unwrap_or_else(|| panic!("`{label}` is in the element list"))
}

fn three_boxes() -> Dom {
    Dom::create_body()
        .with_child(a_box("Ticked", Some(AccessibilityState::CheckedTrue)))
        .with_child(a_box("Unticked", Some(AccessibilityState::CheckedFalse)))
        .with_child(a_box("Some", Some(AccessibilityState::CheckedMixed)))
        .with_child(a_box("Plain", None))
}

#[test]
fn a_box_is_ticked_unticked_or_mixed_and_a_plain_node_is_none_of_them() {
    let mut lw = LayoutWindow::new(FcFontCache::build()).unwrap();
    let snapshot = snapshot_of(&mut lw, three_boxes());
    assert_eq!(named(&snapshot, "Ticked").checked, Some(A11yChecked::Checked));
    assert_eq!(named(&snapshot, "Unticked").checked, Some(A11yChecked::Unchecked));
    assert_eq!(named(&snapshot, "Some").checked, Some(A11yChecked::Mixed), "a mixed box is told as mixed, not as unticked");
    assert_eq!(named(&snapshot, "Plain").checked, None);
    let some = named(&snapshot, "Some");
    assert!(some.is_mixed() && !some.is_checked(), "mixed is not checked");
    assert!(named(&snapshot, "Ticked").is_checked() && !named(&snapshot, "Ticked").is_mixed());
}

#[test]
fn only_a_mixed_box_has_a_word_for_its_state() {
    let mut lw = LayoutWindow::new(FcFontCache::build()).unwrap();
    let snapshot = snapshot_of(&mut lw, three_boxes());
    assert_eq!(named(&snapshot, "Some").state_word.as_deref(), Some("Partially checked"));
    for other in ["Ticked", "Unticked", "Plain"] {
        assert_eq!(named(&snapshot, other).state_word, None, "{other} has no word for its state");
    }
}

#[test]
fn the_word_is_said_in_the_language_of_the_window() {
    let mut lw = LayoutWindow::new(FcFontCache::build()).unwrap();
    let _ = lw.set_locale("de");
    let snapshot = snapshot_of(&mut lw, three_boxes());
    assert_eq!(named(&snapshot, "Some").state_word.as_deref(), Some("Teilweise ausgew\u{00E4}hlt"));
    assert_eq!(MIXED_WORD_KEY, "azul-a11y-checked-mixed", "the key an app defines to say it in its own words");
}
